//! Calendario: reclamar horarios de actividades de la legión.
//!
//! Mejoras respecto del original:
//! - "Hoy", días pasados, actividades terminadas y la validación de "ya pasó" usan la hora de España sincronizada con
//!   el servidor (el original usaba el reloj del navegador y la zona horaria local).
//! - El chequeo de superposición antes de guardar consulta la base (día anterior, el día y el siguiente) en vez de mirar
//!   solo los eventos de la grilla visible, y los horarios ya reclamados se actualizan al cambiar la fecha.
//! - Una edición que la base rechaza en silencio (se venció la ventana de 5 minutos) avisa "No tenés permiso".
//! - Los organizadores que se mandan se limitan a miembros existentes y activos (más uno mismo).
//! - Al guardar en otra fecha, el calendario salta a ese mes.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, Timelike};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;
use wasm_bindgen::JsCast;

use crate::config::{self, TipoEvento, ESPECIALIDADES_CAP, TIPOS_EVENTO};
use crate::estado::{app, Ruta};
use crate::modelos::{ordenar_miembros, Evento, Miembro};
use crate::sb::rest::de;
use crate::sb::Error;
use crate::ui::fecha::SelectorFecha;
use crate::ui::{abrir_modal, aviso, aviso_error, cerrar_modal_id, confirmar, fallo, hay_modal, valor, Vacio};
use crate::util::{ahora_es, fecha_hora, fecha_larga, fecha_larga_sin_anio, hoy, iso, minutos_desde, nombre_mes, para_buscar, parse_fecha, DIAS};

const MAX_HORAS_EVENTO: i64 = 2;
const MINUTOS_EDITAR_EV: f64 = 5.0;

thread_local! {
    /// Mes que se estaba mirando (persiste al cambiar de sección, como `estado.cal` del original).
    static MES_VISTO: Cell<Option<(i32, u32)>> = const { Cell::new(None) };
}

// ------------------------------------------------------------------ helpers de fechas y eventos

fn mes_actual() -> (i32, u32) {
    let h = hoy();
    (h.year(), h.month())
}

fn clave_mes(m: (i32, u32)) -> i32 {
    m.0 * 12 + m.1 as i32
}

/// Las 42 celdas (6 semanas) desde el lunes de la semana del 1°.
fn dias_grilla(anio: i32, mes: u32) -> Vec<NaiveDate> {
    let primero = NaiveDate::from_ymd_opt(anio, mes, 1).unwrap_or_else(hoy);
    let inicio = primero - Duration::days(primero.weekday().num_days_from_monday() as i64);
    (0..42).map(|i| inicio + Duration::days(i)).collect()
}

/// `^\d{1,2}:\d{2}$`
fn hora_valida(h: &str) -> bool {
    match h.split_once(':') {
        Some((a, b)) => (1..=2).contains(&a.len()) && a.chars().all(|c| c.is_ascii_digit()) && b.len() == 2 && b.chars().all(|c| c.is_ascii_digit()),
        None => false,
    }
}

fn pad_hora(h: &str) -> String {
    if h.len() == 4 {
        format!("0{h}")
    } else {
        h.to_string()
    }
}

fn hora_de(e: &Evento) -> &str {
    e.hora.as_deref().unwrap_or("")
}

fn hora_fin_de(e: &Evento) -> &str {
    e.hora_fin.as_deref().unwrap_or("")
}

fn tipo_de(e: &Evento) -> &str {
    e.tipo.as_deref().unwrap_or("")
}

/// Fin del evento: fecha + hora_fin (al día siguiente si es ≤ inicio); sin hora_fin, 23:59.
fn fin_ev(e: &Evento) -> Option<NaiveDateTime> {
    let d = parse_fecha(&e.fecha)?;
    let hf = hora_fin_de(e);
    let fin = if hora_valida(hf) { pad_hora(hf) } else { "23:59".to_string() };
    let mut t = fecha_hora(d, &fin)?;
    if !hf.is_empty() && !hora_de(e).is_empty() && fin <= pad_hora(hora_de(e)) {
        t += Duration::days(1);
    }
    Some(t)
}

fn termino(e: &Evento, ahora: NaiveDateTime) -> bool {
    fin_ev(e).map(|f| f < ahora).unwrap_or(false)
}

/// Rango `[inicio, fin)` del evento; fin = hora_fin (+1 día si ≤ inicio) o inicio + 2 h. Sin hora válida = None.
fn rango_ev(fecha: &str, hora: &str, hora_fin: &str) -> Option<(NaiveDateTime, NaiveDateTime)> {
    let d = parse_fecha(fecha)?;
    let ini = fecha_hora(d, hora)?;
    let fin = if hora_valida(hora_fin) {
        let mut f = fecha_hora(d, hora_fin)?;
        if f <= ini {
            f += Duration::days(1);
        }
        f
    } else {
        ini + Duration::hours(2)
    };
    Some((ini, fin))
}

fn horario_ev(e: &Evento) -> String {
    let (h, hf) = (hora_de(e), hora_fin_de(e));
    if h.is_empty() {
        String::new()
    } else if hf.is_empty() {
        h.to_string()
    } else {
        format!("{h} a {hf}")
    }
}

fn nombre_especialidad(k: &str) -> Option<&'static str> {
    ESPECIALIDADES_CAP.iter().find(|(c, _)| *c == k).map(|(_, n)| *n)
}

/// "Capacitación élite (Asalto)"
fn nombre_tipo_ev(e: &Evento) -> String {
    let t = if tipo_de(e).is_empty() { "Actividad" } else { tipo_de(e) };
    match e.especialidad.as_deref().and_then(nombre_especialidad) {
        Some(n) => format!("{t} ({n})"),
        None => t.to_string(),
    }
}

fn corto_tipo(t: &str) -> String {
    match config::tipo_evento(t) {
        Some(x) => x.corto.to_string(),
        None if t.is_empty() => "Actividad".into(),
        None => t.to_string(),
    }
}

fn admite_especialidad(t: &str) -> bool {
    config::tipo_evento(t).map(|x| x.especialidad).unwrap_or(false)
}

fn ordenar_por_hora(l: &mut [Evento]) {
    l.sort_by(|a, b| {
        let ha = if hora_de(a).is_empty() { "99".to_string() } else { pad_hora(hora_de(a)) };
        let hb = if hora_de(b).is_empty() { "99".to_string() } else { pad_hora(hora_de(b)) };
        ha.cmp(&hb)
    });
}

fn tipos_propios(en_bu: bool) -> Vec<&'static TipoEvento> {
    let a = app();
    TIPOS_EVENTO.iter().filter(|t| a.puede_tipo_evento(t.nombre, en_bu)).collect()
}

/// Capitán en adelante, cualquier evento; quien lo cargó, solo durante los primeros 5 minutos (la base lo vuelve a controlar).
fn puedo_editar(e: &Evento, editable: bool) -> bool {
    let a = app();
    if a.mi_rango() >= 5 || a.es_admin() {
        return true;
    }
    let mio = e.creado_por.as_deref().map(|p| !p.is_empty() && p == a.mi_perfil_id()).unwrap_or(false);
    editable && mio && !e.creado_en.is_empty() && minutos_desde(&e.creado_en) < MINUTOS_EDITAR_EV
}

fn desplazar(el: &web_sys::Element, bloque: &str, suave: bool) {
    let op = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&op, &"behavior".into(), &(if suave { "smooth" } else { "auto" }).into());
    let _ = js_sys::Reflect::set(&op, &"block".into(), &bloque.into());
    if let Ok(f) = js_sys::Reflect::get(el, &"scrollIntoView".into()) {
        if let Ok(f) = f.dyn_into::<js_sys::Function>() {
            let _ = f.call1(el, &op);
        }
    }
}

// ------------------------------------------------------------------ estado de la vista

#[derive(Clone, Copy)]
struct Ctx {
    mes: RwSignal<(i32, u32)>,
    eventos: RwSignal<Vec<Evento>>,
    miembros: RwSignal<Arc<HashMap<i64, Miembro>>>,
    candidatos: RwSignal<Arc<Vec<Miembro>>>,
    en_bu: RwSignal<bool>,
    dia_sel: RwSignal<NaiveDate>,
    abierto: RwSignal<Option<i64>>,
    pedido: StoredValue<u64>,
}

impl Ctx {
    fn nombre_org(&self, id: i64) -> String {
        self.miembros.with_untracked(|m| m.get(&id).map(|m| m.nombre_completo()).unwrap_or_else(|| "¿?".into()))
    }
}

/// Carga los eventos de la grilla del mes visible (sin los terminados).
fn cargar(c: Ctx) {
    let mut m = c.mes.get_untracked();
    if clave_mes(m) < clave_mes(mes_actual()) {
        m = mes_actual();
        c.mes.set(m);
    }
    MES_VISTO.with(|x| x.set(Some(m)));
    let n = c.pedido.get_value() + 1;
    c.pedido.set_value(n);
    let dias = dias_grilla(m.0, m.1);
    spawn_local(async move {
        let r = crate::api::listar_eventos(&iso(dias[0]), &iso(dias[41])).await;
        if c.pedido.try_get_value() != Some(n) {
            return;
        }
        match r {
            Ok(l) => {
                let ahora = ahora_es();
                c.eventos.try_set(l.into_iter().filter(|e| !termino(e, ahora)).collect());
            }
            Err(e) => fallo(&e),
        }
    });
}

fn mover(c: Ctx, delta: i32) {
    let (a, m) = c.mes.get_untracked();
    let n = crate::util::mover_mes(a, m, delta);
    if clave_mes(n) < clave_mes(mes_actual()) {
        return;
    }
    c.mes.set(n);
    cargar(c);
}

fn elegir(c: Ctx, d: NaiveDate, evento: Option<i64>) {
    if d < hoy() {
        return;
    }
    c.dia_sel.set(d);
    c.abierto.set(evento);
    if crate::util::window().inner_width().ok().and_then(|w| w.as_f64()).unwrap_or(2000.0) <= 1100.0 {
        if let Some(p) = crate::util::window().document().and_then(|d| d.get_element_by_id("cal-panel")) {
            desplazar(&p, "start", true);
        }
    }
}

async fn borrar(c: Ctx, e: Evento, modal: Option<Arc<AtomicU64>>) {
    if !confirmar("Borrar actividad", &format!("¿Borrar \"{}\"?", e.titulo), "Borrar").await {
        return;
    }
    match de("eventos").eq("id", e.id).delete().await {
        Ok(()) => {
            if let Some(m) = modal {
                cerrar_modal_id(m.load(Ordering::Relaxed));
            }
            c.abierto.try_set(None);
            aviso("Actividad borrada.");
            cargar(c);
        }
        Err(er) => fallo(&er),
    }
}

// ------------------------------------------------------------------ vista

#[component]
pub fn Calendario(ruta: Ruta) -> impl IntoView {
    let _ = ruta;
    let inicial = MES_VISTO.with(|x| x.get()).filter(|m| clave_mes(*m) >= clave_mes(mes_actual())).unwrap_or_else(mes_actual);
    let c = Ctx {
        mes: RwSignal::new(inicial),
        eventos: RwSignal::new(vec![]),
        miembros: RwSignal::new(Arc::new(HashMap::new())),
        candidatos: RwSignal::new(Arc::new(vec![])),
        en_bu: RwSignal::new(false),
        dia_sel: RwSignal::new(hoy()),
        abierto: RwSignal::new(None),
        pedido: StoredValue::new(0),
    };
    let listo = RwSignal::new(false);

    spawn_local(async move {
        let mi = app().mi_miembro_id();
        let (bu, ms) = futures::join!(crate::estado::ids_bu(), crate::api::listar_miembros());
        let ms = ms.unwrap_or_default();
        c.en_bu.try_set(mi.map(|id| bu.contains(&id)).unwrap_or(false));
        let mut cand: Vec<Miembro> = ms.iter().filter(|m| m.activo).cloned().collect();
        ordenar_miembros(&mut cand);
        c.candidatos.try_set(Arc::new(cand));
        c.miembros.try_set(Arc::new(ms.into_iter().map(|m| (m.id, m)).collect()));
        if listo.try_set(true).is_none() {
            cargar(c);
        }
    });
    crate::sb::realtime::suscribir_vista(&["eventos"], move || {
        if !hay_modal() {
            cargar(c);
        }
    });

    let hoy_btn = move |_| {
        c.dia_sel.set(hoy());
        c.abierto.set(None);
        c.mes.set(mes_actual());
        cargar(c);
    };
    let leyenda = TIPOS_EVENTO
        .iter()
        .map(|t| view! { <span><i style=format!("background:{}", t.color)></i>{t.nombre}</span> })
        .collect_view();
    let reglas = format!("{} Reglas", config::svg_icono("reglamento", "§"));

    view! {
        <Show when=move || listo.get() fallback=|| view! { <Vacio texto="Cargando…"/> }>
            <div class="cal-layout">
                <div class="cal" id="cal">{move || grilla(c)}</div>
                <aside class="cal-lado">
                    <div class="tarjeta cal-nav">
                        <button class="btn chico" aria-label="Mes anterior" disabled=move || clave_mes(c.mes.get()) <= clave_mes(mes_actual())
                            on:click=move |_| mover(c, -1)>"‹"</button>
                        <h2 id="cal-titulo">{move || { let (a, m) = c.mes.get(); format!("{} {}", nombre_mes(m), a) }}</h2>
                        <button class="btn chico" aria-label="Mes siguiente" on:click=move |_| mover(c, 1)>"›"</button>
                        <button class="btn chico" id="cal-hoy" title="Volver a hoy" on:click=hoy_btn>"Hoy"</button>
                        <a class="btn chico cal-reglas" href="#/reglamento" title="Reglas del calendario (Reglamento)" inner_html=reglas.clone()></a>
                    </div>
                    <div class="tarjeta cal-panel" id="cal-panel">{move || panel(c)}</div>
                    <div class="tarjeta cal-leyenda">
                        <h3>"Tipos de actividad"</h3>
                        <div>{leyenda.clone()}</div>
                    </div>
                </aside>
            </div>
        </Show>
    }
}

fn grilla(c: Ctx) -> AnyView {
    let (anio, mes) = c.mes.get();
    let evs = c.eventos.get();
    let ms = c.miembros.get();
    let hoy = hoy();
    let cab = DIAS.iter().map(|d| view! { <div class="cal-dia-nombre">{*d}</div> }).collect_view();
    let celdas = dias_grilla(anio, mes)
        .into_iter()
        .map(|d| {
            let iso_d = iso(d);
            let mut del: Vec<Evento> = evs.iter().filter(|e| e.fecha.get(..10) == Some(iso_d.as_str())).cloned().collect();
            ordenar_por_hora(&mut del);
            // Todos los días miden lo mismo: entran 2 actividades y, si hay más, "+N más" (se ven todas en el panel).
            let n_vis = if del.len() > 2 { 1 } else { del.len() };
            let mas = del.len() - n_vis;
            let clase = format!(
                "cal-dia {}{}{}",
                if d < hoy { "pasado" } else { "puede" },
                if d.month() != mes { " fuera" } else { "" },
                if d == hoy { " hoy" } else { "" }
            );
            let botones = del.into_iter().take(n_vis).map(|e| boton_evento(c, e, &ms, d)).collect_view();
            view! {
                <div class=clase class:elegido=move || c.dia_sel.get() == d on:click=move |_| elegir(c, d, None)>
                    <span class="cal-num">{d.day()}</span>
                    {botones}
                    {(mas > 0).then(|| view! { <span class="cal-mas">{format!("+{mas} actividades más")}</span> })}
                </div>
            }
        })
        .collect_view();
    view! { {cab}{celdas} }.into_any()
}

fn boton_evento(c: Ctx, e: Evento, ms: &HashMap<i64, Miembro>, d: NaiveDate) -> impl IntoView {
    let id = e.id;
    let tipo = tipo_de(&e).to_string();
    let completo = |i: &i64| ms.get(i).map(|m| m.nombre_completo()).unwrap_or_else(|| "¿?".into());
    let mut tt = nombre_tipo_ev(&e);
    if !hora_de(&e).is_empty() {
        tt.push_str(&format!(" · {}", horario_ev(&e)));
    }
    tt.push_str(&format!("\n{}", e.titulo));
    if let Some(desc) = e.descripcion.as_deref().filter(|x| !x.is_empty()) {
        tt.push_str(&format!("\n“{desc}”"));
    }
    if !e.organizadores.is_empty() {
        tt.push_str(&format!("\nProgramado por: {}", e.organizadores.iter().map(completo).collect::<Vec<_>>().join(", ")));
    }
    let hora = (!hora_de(&e).is_empty()).then(|| {
        let t = if hora_fin_de(&e).is_empty() { hora_de(&e).to_string() } else { format!("{}–{}", hora_de(&e), hora_fin_de(&e)) };
        view! { <span class="cal-ev-hora">{t}</span> }
    });
    let orgs = (!e.organizadores.is_empty()).then(|| {
        let n = e.organizadores.iter().map(|i| ms.get(i).map(|m| m.nombre.clone()).unwrap_or_else(|| "¿?".into())).collect::<Vec<_>>().join(", ");
        view! { <span class="cal-ev-org">{n}</span> }
    });
    view! {
        <button class="cal-evento" style=format!("background:{};color:{}", config::color_tipo(&tipo), config::texto_tipo(&tipo)) title=tt
            on:click=move |ev| { ev.stop_propagation(); elegir(c, d, Some(id)); }>
            <span class="cal-ev-linea"><span class="cal-ev-tipo">{corto_tipo(&tipo)}</span>{hora}</span>
            <span class="cal-ev-titulo">{e.titulo.clone()}</span>
            {orgs}
        </button>
    }
}

/// Panel derecho: las actividades del día elegido; cada una se expande para ver los detalles.
fn panel(c: Ctx) -> AnyView {
    let d = c.dia_sel.get();
    let iso_d = iso(d);
    let mut del: Vec<Evento> = c.eventos.with(|l| l.iter().filter(|e| e.fecha.get(..10) == Some(iso_d.as_str())).cloned().collect());
    ordenar_por_hora(&mut del);
    let n = del.len();
    let editable = !tipos_propios(c.en_bu.get()).is_empty();
    let cuenta = match n {
        0 => String::new(),
        1 => "1 actividad".into(),
        n => format!("{n} actividades"),
    };
    let items = if n == 0 {
        view! { <div class="vacio">"No hay actividades planeadas este día."</div> }.into_any()
    } else {
        del.into_iter().map(|e| item_panel(c, e, editable)).collect_view().into_any()
    };
    view! {
        <div class="cal-panel-cab">
            <h3>{fecha_larga_sin_anio(d)}</h3>
            <span class="dato-etiqueta">{cuenta}</span>
        </div>
        {items}
        {(editable && d >= hoy()).then(|| view! {
            <button class="btn primario cal-panel-nuevo" id="cal-nuevo-dia" on:click=move |_| abrir_form(c, nuevo(c, d))>"+ Nueva actividad este día"</button>
        })}
    }
    .into_any()
}

fn item_panel(c: Ctx, e: Evento, editable: bool) -> impl IntoView {
    let id = e.id;
    let ab = move || c.abierto.get() == Some(id);
    let hora = if hora_de(&e).is_empty() {
        view! { "—" }.into_any()
    } else {
        let hf = (!hora_fin_de(&e).is_empty()).then(|| view! { <small>{format!("a {}", hora_fin_de(&e))}</small> });
        view! { {hora_de(&e).to_string()}{hf} }.into_any()
    };
    let puede = puedo_editar(&e, editable);
    let e2 = e.clone();
    let detalle = move || {
        if !ab() {
            return None;
        }
        let e = e2.clone();
        let desc = e.descripcion.clone().filter(|x| !x.is_empty());
        let orgs = if e.organizadores.is_empty() {
            view! { <span class="tenue">"—"</span> }.into_any()
        } else {
            e.organizadores.iter().map(|i| view! { <span class="chip-acomp">{c.nombre_org(*i)}</span>" " }).collect_view().into_any()
        };
        let (ee, eb) = (e.clone(), e.clone());
        Some(view! {
            <div class="cal-item-det">
                <p class="cal-item-desc">{match desc { Some(t) => view! { {t} }.into_any(), None => view! { <span class="tenue">"Sin descripción."</span> }.into_any() }}</p>
                <div><span class="dato-etiqueta">"Programada por"</span><div>{orgs}</div></div>
                {puede.then(move || view! {
                    <div class="cal-item-acc">
                        <button class="btn chico" on:click=move |_| abrir_form(c, ee.clone())>"Editar"</button>
                        <button class="btn chico peligro" on:click=move |_| { let e = eb.clone(); spawn_local(borrar(c, e, None)); }>"Borrar"</button>
                    </div>
                })}
            </div>
        })
    };
    view! {
        <div class="cal-item" class:abierto=ab style=format!("--c:{}", config::color_tipo(tipo_de(&e)))>
            <button class="cal-item-cab" aria-expanded=move || ab().to_string()
                on:click=move |_| c.abierto.update(|x| *x = if *x == Some(id) { None } else { Some(id) })>
                <span class="cal-item-hora">{hora}</span>
                <span class="cal-item-tit"><strong>{e.titulo.clone()}</strong><small>{nombre_tipo_ev(&e)}</small></span>
                <span class="cal-item-flecha">{move || if ab() { "▴" } else { "▾" }}</span>
            </button>
            {detalle}
        </div>
    }
}

/// Valores de una actividad nueva: hora actual, una hora de duración, el primer tipo permitido y uno mismo de organizador.
fn nuevo(c: Ctx, d: NaiveDate) -> Evento {
    let ahora = ahora_es();
    let tipo = tipos_propios(c.en_bu.get_untracked()).first().map(|t| t.nombre.to_string()).unwrap_or_default();
    Evento {
        fecha: iso(d),
        hora: Some(format!("{:02}:{:02}", ahora.hour(), ahora.minute())),
        hora_fin: Some(format!("{:02}:{:02}", (ahora.hour() + 1) % 24, ahora.minute())),
        tipo: Some(tipo),
        organizadores: app().mi_miembro_id().into_iter().collect(),
        ..Default::default()
    }
}

fn abrir_form(c: Ctx, e: Evento) {
    let editable = !tipos_propios(c.en_bu.get_untracked()).is_empty();
    let solo_ver = if e.id != 0 { !puedo_editar(&e, editable) } else { !editable };
    let titulo = if solo_ver {
        e.titulo.clone()
    } else if e.id != 0 {
        "Editar actividad".into()
    } else {
        "Nueva actividad".into()
    };
    let mid = Arc::new(AtomicU64::new(0));
    let m2 = mid.clone();
    let id = abrir_modal(titulo, "", move || {
        if solo_ver {
            view! { <VerEvento e=e.clone() c=c mid=m2.clone()/> }.into_any()
        } else {
            view! { <FormEvento e=e.clone() c=c mid=m2.clone()/> }.into_any()
        }
    });
    mid.store(id, Ordering::Relaxed);
}

/// Vista de solo lectura (cuando ya no se puede editar).
#[component]
fn VerEvento(e: Evento, c: Ctx, mid: Arc<AtomicU64>) -> impl IntoView {
    let fecha = parse_fecha(&e.fecha).map(fecha_larga).unwrap_or_default();
    let horario = if hora_de(&e).is_empty() { String::new() } else { format!(" · {}", horario_ev(&e)) };
    let desc = e.descripcion.clone().filter(|x| !x.is_empty());
    let orgs = (!e.organizadores.is_empty()).then(|| {
        let chips = e.organizadores.iter().map(|i| view! { <span class="chip-acomp">{c.nombre_org(*i)}</span>" " }).collect_view();
        view! { <p style="margin:0 0 16px"><span class="dato-etiqueta">"Programado por"</span><br/>{chips}</p> }
    });
    view! {
        <p class="dato-etiqueta" style="margin:0 0 6px">
            <i class="punto" style=format!("display:inline-block;background:{}", config::color_tipo(tipo_de(&e)))></i>" "{nombre_tipo_ev(&e)}
        </p>
        <p style="margin:0 0 12px"><strong>{fecha}</strong>{horario}</p>
        <p style="white-space:pre-wrap;line-height:1.5;margin:0 0 12px">
            {match desc { Some(t) => view! { {t} }.into_any(), None => view! { <span style="color:var(--texto-3)">"Sin descripción."</span> }.into_any() }}
        </p>
        {orgs}
        <div class="modal-pie"><button class="btn" on:click=move |_| cerrar_modal_id(mid.load(Ordering::Relaxed))>"Cerrar"</button></div>
    }
}

#[component]
fn FormEvento(e: Evento, c: Ctx, mid: Arc<AtomicU64>) -> impl IntoView {
    let a = app();
    let yo = a.mi_miembro_id();
    let es_nuevo = e.id == 0;
    let en_bu = c.en_bu.get_untracked();
    let opciones: Vec<&'static TipoEvento> =
        TIPOS_EVENTO.iter().filter(|t| Some(t.nombre) == e.tipo.as_deref() || a.puede_tipo_evento(t.nombre, en_bu)).collect();
    let tipo_ini = e.tipo.clone().filter(|t| opciones.iter().any(|o| o.nombre == t)).or_else(|| opciones.first().map(|o| o.nombre.to_string())).unwrap_or_default();

    let titulo = RwSignal::new(e.titulo.clone());
    let fecha = RwSignal::new(e.fecha.clone());
    let hora = RwSignal::new(e.hora.clone().unwrap_or_default());
    let hora_fin = RwSignal::new(e.hora_fin.clone().unwrap_or_default());
    let tipo = RwSignal::new(tipo_ini);
    let esp = RwSignal::new(e.especialidad.clone().unwrap_or_default());
    let desc = RwSignal::new(e.descripcion.clone().unwrap_or_default());
    let orgs = RwSignal::new(e.organizadores.clone());
    let buscar = RwSignal::new(String::new());
    let marcado = RwSignal::new(0usize);
    let res_vis = RwSignal::new(false);
    let guardando = RwSignal::new(false);
    let input_org = NodeRef::<leptos::html::Input>::new();
    let res_ref = NodeRef::<leptos::html::Div>::new();
    let cands = StoredValue::new(c.candidatos.get_untracked());
    let original = StoredValue::new(e.clone());

    // Horarios ya reclamados ese día (se consultan a la base al cambiar la fecha).
    let id_ev = e.id;
    let otros_del_dia = move |l: &[Evento], f: &str| -> Vec<Evento> {
        let ahora = ahora_es();
        let mut v: Vec<Evento> =
            l.iter().filter(|o| o.id != id_ev && o.fecha.get(..10) == Some(f) && !hora_de(o).is_empty() && !termino(o, ahora)).cloned().collect();
        ordenar_por_hora(&mut v);
        v
    };
    let ocupados = RwSignal::new(c.eventos.with_untracked(|l| otros_del_dia(l, &e.fecha)));
    Effect::new(move |previa: Option<String>| {
        let f = fecha.get();
        if previa.as_deref() != Some(f.as_str()) && parse_fecha(&f).is_some() {
            let f2 = f.clone();
            spawn_local(async move {
                if let Ok(l) = crate::api::listar_eventos(&f2, &f2).await {
                    if fecha.try_get_untracked().as_deref() == Some(f2.as_str()) {
                        ocupados.try_set(otros_del_dia(&l, &f2));
                    }
                }
            });
        }
        f
    });
    let ayuda_ocupados = move || {
        let l = ocupados.get();
        if l.is_empty() {
            view! { {format!("Máximo {MAX_HORAS_EVENTO} horas.")}" Ese día no hay otros horarios reclamados." }.into_any()
        } else {
            let n = l.len();
            let partes = l
                .into_iter()
                .enumerate()
                .map(|(i, o)| {
                    let t = if hora_fin_de(&o).is_empty() { hora_de(&o).to_string() } else { format!("{}–{}", hora_de(&o), hora_fin_de(&o)) };
                    view! { <b>{t}</b>{if i + 1 < n { ", " } else { "." }} }
                })
                .collect_view();
            view! { {format!("Máximo {MAX_HORAS_EVENTO} horas.")}" Ya reclamados ese día: "{partes} }.into_any()
        }
    };

    // ---- organizadores
    let nombre = move |id: i64| c.nombre_org(id);
    let texto_m = |m: &Miembro| {
        para_buscar(&format!(
            "{} {} {} {} {}",
            m.grado(),
            m.nombre,
            m.nombre_jedi.as_deref().unwrap_or(""),
            m.discord_id.as_deref().unwrap_or(""),
            m.elite()
        ))
    };
    let coincid = move || -> Vec<Miembro> {
        let q = para_buscar(buscar.get().trim());
        let ps: Vec<&str> = q.split_whitespace().collect();
        let os = orgs.get();
        cands.with_value(|l| l.iter().filter(|m| !os.contains(&m.id) && ps.iter().all(|p| texto_m(m).contains(p))).take(40).cloned().collect())
    };
    let enfocar = move || {
        if let Some(i) = input_org.get_untracked() {
            let _ = i.focus();
        }
    };
    let elegir_org = move |id: i64| {
        orgs.update(|o| {
            if !o.contains(&id) {
                o.push(id);
            }
        });
        buscar.set(String::new());
        marcado.set(0);
        res_vis.set(true);
        enfocar();
    };
    let ver_marcado = move || {
        request_animation_frame(move || {
            if let Some(r) = res_ref.get_untracked() {
                if let Ok(Some(el)) = r.query_selector(".res-acomp.marcado") {
                    desplazar(&el, "nearest", false);
                }
            }
        });
    };
    let teclas = move |ev: web_sys::KeyboardEvent| {
        let n = coincid().len();
        match ev.key().as_str() {
            "ArrowDown" => {
                ev.prevent_default();
                res_vis.set(true);
                marcado.update(|m| *m = (*m + 1).min(n.saturating_sub(1)));
                ver_marcado();
            }
            "ArrowUp" => {
                ev.prevent_default();
                marcado.update(|m| *m = m.saturating_sub(1));
                ver_marcado();
            }
            "Enter" => {
                ev.prevent_default();
                if res_vis.get_untracked() {
                    if let Some(m) = coincid().get(marcado.get_untracked().min(n.saturating_sub(1))) {
                        elegir_org(m.id);
                    }
                }
            }
            "Escape" => {
                ev.stop_propagation();
                res_vis.set(false);
            }
            "Backspace" if buscar.get_untracked().is_empty() => {
                let ult = orgs.with_untracked(|o| o.last().copied());
                if let Some(u) = ult {
                    if Some(u) != yo {
                        orgs.update(|o| {
                            o.pop();
                        });
                    }
                }
            }
            _ => {}
        }
    };
    let chips = move || {
        orgs.get()
            .into_iter()
            .map(|id| {
                if Some(id) == yo {
                    view! {
                        <span class="chip-acomp chip-fijo" title="Sos quien carga el evento: no te podés quitar">{nombre(id)}" "<small>"(vos)"</small></span>
                    }
                    .into_any()
                } else {
                    view! {
                        <span class="chip-acomp">{nombre(id)}
                            <button type="button" aria-label="Quitar" on:click=move |ev| { ev.stop_propagation(); orgs.update(|o| o.retain(|x| *x != id)); enfocar(); }>"×"</button>
                        </span>
                    }
                    .into_any()
                }
            })
            .collect_view()
    };
    let resultados = move || {
        let l = coincid();
        if l.is_empty() {
            return view! { <div class="res-vacio">"Nadie coincide con la búsqueda."</div> }.into_any();
        }
        let tope = l.len() - 1;
        l.into_iter()
            .enumerate()
            .map(|(i, m)| {
                let id = m.id;
                let elite = m.es_elite().then(|| view! { <span class="etiqueta admin">{m.elite().to_string()}</span> });
                view! {
                    <div class="res-acomp" class:marcado=move || marcado.get().min(tope) == i
                        on:mousedown=move |ev| { ev.prevent_default(); elegir_org(id); }>
                        <span class="res-rango">{m.grado().to_string()}</span><span class="res-nombre">{m.nombre.clone()}</span>{elite}
                    </div>
                }
            })
            .collect_view()
            .into_any()
    };

    // ---- guardar
    let mid_g = mid.clone();
    let enviar = move |ev: web_sys::SubmitEvent| {
        ev.prevent_default();
        if guardando.get_untracked() {
            return;
        }
        let e = original.get_value();
        let (f, h, hf) = (fecha.get_untracked(), hora.get_untracked(), hora_fin.get_untracked());
        let Some(fd) = parse_fecha(&f) else {
            aviso_error("Elegí la fecha.");
            return;
        };
        if !h.is_empty() && !hf.is_empty() && h == hf {
            aviso_error("La hora de finalización tiene que ser distinta de la de inicio.");
            return;
        }
        if !hf.is_empty() && h.is_empty() {
            aviso_error("Poné también la hora de inicio.");
            return;
        }
        let cambia = es_nuevo || f != e.fecha || h != hora_de(&e) || hf != hora_fin_de(&e);
        let t = tipo.get_untracked();
        let mut lista_orgs = orgs.get_untracked();
        c.miembros.with_untracked(|ms| lista_orgs.retain(|id| Some(*id) == yo || ms.get(id).map(|m| m.activo).unwrap_or(false)));
        let mut cuerpo = json!({
            "titulo": titulo.get_untracked().trim(),
            "fecha": f,
            "hora": h,
            "hora_fin": if hf.is_empty() { serde_json::Value::Null } else { hf.clone().into() },
            "tipo": t,
            "descripcion": desc.get_untracked().trim(),
            "organizadores": lista_orgs,
            "especialidad": if admite_especialidad(&t) && !esp.get_untracked().is_empty() { esp.get_untracked().into() } else { serde_json::Value::Null },
        });
        if es_nuevo {
            cuerpo["creado_por"] = a.mi_perfil_id().into();
        }
        let mid = mid_g.clone();
        guardando.set(true);
        spawn_local(async move {
            let r: Result<(), Error> = async {
                if cambia {
                    if let Some(r) = rango_ev(&f, &h, &hf) {
                        if r.1 - r.0 > Duration::hours(MAX_HORAS_EVENTO) {
                            return Err(Error::nuevo(format!("Una actividad puede durar como máximo {MAX_HORAS_EVENTO} horas.")));
                        }
                        // Se consulta la base (no solo la grilla visible): día anterior, el día y el siguiente.
                        let otros = match crate::api::listar_eventos(&iso(fd - Duration::days(1)), &iso(fd + Duration::days(1))).await {
                            Ok(l) => l,
                            Err(_) => c.eventos.get_untracked(),
                        };
                        let choca = otros.iter().find(|o| {
                            o.id != e.id && rango_ev(&o.fecha, hora_de(o), hora_fin_de(o)).map(|x| x.0 < r.1 && r.0 < x.1).unwrap_or(false)
                        });
                        if let Some(o) = choca {
                            let fin = if hora_fin_de(o).is_empty() { String::new() } else { format!(" a {}", hora_fin_de(o)) };
                            return Err(Error::nuevo(format!("Ese horario ya está reclamado por \"{}\" ({}{}).", o.titulo, hora_de(o), fin)));
                        }
                    }
                    let cuando = fecha_hora(fd, if h.is_empty() { "23:59" } else { &h });
                    if cuando.map(|x| x < ahora_es() - Duration::seconds(60)).unwrap_or(false) {
                        return Err(Error::nuevo("No se pueden programar eventos en una fecha u hora que ya pasó."));
                    }
                }
                let filas: Vec<Evento> =
                    if es_nuevo { de("eventos").insert(&cuerpo).await? } else { de("eventos").eq("id", e.id).update(&cuerpo).await? };
                if filas.is_empty() {
                    return Err(Error::nuevo("No tenés permiso para hacer esto."));
                }
                Ok(())
            }
            .await;
            match r {
                Ok(()) => {
                    cerrar_modal_id(mid.load(Ordering::Relaxed));
                    aviso("Actividad guardada.");
                    if es_nuevo || f != e.fecha {
                        c.dia_sel.try_set(fd);
                        let (ma, mm) = c.mes.get_untracked();
                        if !dias_grilla(ma, mm).contains(&fd) {
                            c.mes.try_set((fd.year(), fd.month()));
                        }
                    }
                    cargar(c);
                }
                Err(er) => {
                    fallo(&er);
                    guardando.try_set(false);
                }
            }
        });
    };
    let mid_b = mid.clone();
    let mid_c = mid.clone();
    let min_fecha: Signal<Option<String>> = Signal::stored(if es_nuevo { Some(iso(hoy())) } else { None });
    let opciones_v = opciones
        .iter()
        .map(|t| {
            let n = t.nombre;
            view! { <option value=n prop:selected=move || tipo.get() == n>{n}</option> }
        })
        .collect_view();
    let especialidades = ESPECIALIDADES_CAP
        .iter()
        .map(|(k, n)| {
            let k = *k;
            view! { <option value=k prop:selected=move || esp.get() == k>{*n}</option> }
        })
        .collect_view();

    view! {
        <form id="form-evento" on:submit=enviar>
            <label class="campo"><span>"Título"</span>
                <input name="titulo" required maxlength="100" prop:value=move || titulo.get() on:input=move |ev| titulo.set(valor(&ev))/>
            </label>
            <div class="fila-campos">
                <div class="campo"><span>"Fecha"</span><SelectorFecha valor=fecha min=min_fecha/></div>
            </div>
            <div class="fila-campos">
                <label class="campo"><span>"Hora de inicio"</span>
                    <input name="hora" type="time" required=es_nuevo prop:value=move || hora.get() on:input=move |ev| hora.set(valor(&ev))/>
                </label>
                <label class="campo"><span>"Hora de finalización"</span>
                    <input name="hora_fin" type="time" required=es_nuevo prop:value=move || hora_fin.get() on:input=move |ev| hora_fin.set(valor(&ev))/>
                </label>
            </div>
            <p class="ayuda" id="horarios-ocupados" style="margin:-6px 0 12px">{ayuda_ocupados}</p>
            <div class="fila-campos">
                <label class="campo"><span>"Tipo"</span>
                    <select name="tipo" on:change=move |ev| tipo.set(valor(&ev))>{opciones_v}</select>
                </label>
                <label class="campo" id="campo-especialidad" hidden=move || !admite_especialidad(&tipo.get())>
                    <span>"Especialidad "<small class="tenue">"(opcional)"</small></span>
                    <select name="especialidad" on:change=move |ev| esp.set(valor(&ev))>
                        <option value="" prop:selected=move || esp.get().is_empty()>"— Sin especificar —"</option>
                        {especialidades}
                    </select>
                </label>
            </div>
            <div class="campo"><span>"¿Quiénes la programan? "<small class="tenue">"(podés sumar a quienes la hacen con vos)"</small></span>
                <div class="selector-acomp" id="selector-org" on:click=move |_| enfocar()>
                    <div class="chips-acomp" id="chips-org">{chips}</div>
                    <input id="buscar-org" node_ref=input_org placeholder="Agregar a alguien: nombre, rango o Discord…" autocomplete="off"
                        prop:value=move || buscar.get()
                        on:input=move |ev| { buscar.set(valor(&ev)); marcado.set(0); res_vis.set(true); }
                        on:focus=move |_| res_vis.set(true)
                        on:blur=move |_| set_timeout(move || { res_vis.try_set(false); }, std::time::Duration::from_millis(120))
                        on:keydown=teclas/>
                </div>
                <div class="resultados-acomp" id="resultados-org" node_ref=res_ref hidden=move || !res_vis.get()>
                    {move || res_vis.get().then(resultados)}
                </div>
            </div>
            <label class="campo"><span>"Descripción"</span>
                <textarea name="descripcion" maxlength="1000" placeholder="¿De qué se trata? Se muestra en el calendario."
                    prop:value=move || desc.get() on:input=move |ev| desc.set(valor(&ev))></textarea>
            </label>
            <div class="modal-pie">
                {(!es_nuevo).then(move || view! {
                    <button type="button" class="btn peligro izq" on:click=move |_| spawn_local(borrar(c, original.get_value(), Some(mid_b.clone())))>"Borrar"</button>
                })}
                <button type="button" class="btn" on:click=move |_| cerrar_modal_id(mid_c.load(Ordering::Relaxed))>"Cancelar"</button>
                <button class="btn primario" disabled=move || guardando.get()>"Guardar"</button>
            </div>
        </form>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn horarios() {
        assert!(hora_valida("9:30") && hora_valida("21:05") && !hora_valida("21:5") && !hora_valida("abc"));
        let (i, f) = rango_ev("2026-12-21", "23:00", "01:00").unwrap();
        assert_eq!(f - i, Duration::hours(2));
        let (i, f) = rango_ev("2026-12-21", "9:30", "").unwrap();
        assert_eq!(f - i, Duration::hours(2));
        assert!(rango_ev("2026-12-21", "", "10:00").is_none());
        let e = Evento { fecha: "2026-12-21".into(), hora: Some("23:00".into()), hora_fin: Some("01:00".into()), ..Default::default() };
        assert_eq!(fin_ev(&e).unwrap().to_string(), "2026-12-22 01:00:00");
        let e = Evento { fecha: "2026-12-21".into(), ..Default::default() };
        assert_eq!(fin_ev(&e).unwrap().to_string(), "2026-12-21 23:59:00");
        assert_eq!(dias_grilla(2026, 12)[0].to_string(), "2026-11-30");
    }
}
