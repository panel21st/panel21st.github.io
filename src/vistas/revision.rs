//! Revisión de actividad (sección `revision`, rango >= 6): cuánto hizo cada uno en el mes, el desglose, y marcar
//! revisado / rechazar / restaurar actividades (spec C §7).
//!
//! Mejoras respecto del original (spec C §11):
//! - Lecturas paginadas (el original cortaba en 1000 actividades).
//! - Los ayudantes ven sus actividades en el desglose ("Ayudó"); el total sigue contando solo a los participantes.
//! - Al revisar un mes pasado figuran también los que se dieron de baja después (y no los que todavía no estaban).
//! - Totales calculados una vez por miembro (no en cada tecla del buscador).
//! - Período en la URL (`#/revision?id=&anio=&mes=`) y tiempo real de actividades e inactividades.
//! - Links de informes y avisos validados (solo https).
#![warn(dead_code)]

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::Datelike;
use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use serde_json::{json, Value};
use wasm_bindgen::JsCast;

use crate::api::R;
use crate::config::{self, nombre_elite};
use crate::estado::{app, Ruta};
use crate::modelos::{comparar_rango, miembro_en_fecha, Actividad, HistorialRango, Inactividad, Miembro, TipoActividad};
use crate::sb::realtime::suscribir_vista;
use crate::sb::rest::{de, rpc_sin};
use crate::ui::{abrir_modal, aviso, cerrar_modal, confirmar, fallo, valor};
use crate::util::{self, nombre_mes, MESES};

use super::planillas::info::staff_de;
use super::planillas::insignia::{fecha_es, fecha_hora_es, nombre_tipo};

/// Tipos que suman en la actividad total (igual que el perfil y el servidor).
const TIPOS_QUE_COMPUTAN: [&str; 6] = ["try_bu", "ent_bu", "ent_21", "ent_esp", "rol_pj", "minirol"];

fn especializacion(e: &str) -> &str {
    match e {
        "ASE" => "Asalto",
        "APE" => "Apoyo",
        "RNE" => "Reconocimiento",
        x => x,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Grupo {
    Comandantes,
    Oficiales,
    Suboficiales,
    Elites,
}

const GRUPOS: [(Grupo, &str); 4] =
    [(Grupo::Comandantes, "Comandantes"), (Grupo::Oficiales, "Oficiales"), (Grupo::Suboficiales, "Suboficiales"), (Grupo::Elites, "Élites")];

fn es_elite_rev(m: &Miembro) -> bool {
    util::es_elite_sin_sgt(m.grado(), m.elite())
}

fn entra(g: Grupo, m: &Miembro) -> bool {
    match g {
        Grupo::Comandantes => m.categoria == "comandantes",
        Grupo::Oficiales => m.categoria == "oficiales",
        Grupo::Suboficiales => m.categoria == "suboficiales",
        Grupo::Elites => es_elite_rev(m),
    }
}

fn titulo_grupo(m: &Miembro) -> String {
    GRUPOS
        .iter()
        .find(|(g, _)| entra(*g, m))
        .map(|(_, t)| t.to_string())
        .unwrap_or_else(|| config::titulo_categoria(&m.categoria).to_string())
}

// ------------------------------------------------------------------ datos

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Revisado {
    miembro_id: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Ajuste {
    miembro_id: i64,
    tipo: String,
    ajuste: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Base {
    miembros: Arc<Vec<Miembro>>,
    tipos: Arc<Vec<TipoActividad>>,
    historial: Arc<Vec<HistorialRango>>,
}

/// Lo de cada miembro en el período (calculado una sola vez por carga).
#[derive(Clone, Debug, Default, PartialEq)]
struct Agg {
    /// Índices de actividades vigentes donde participó o ayudó (desglose), más nuevas primero.
    acts: Vec<usize>,
    rechazadas: Vec<usize>,
    /// (tipo, cantidad incluido el ajuste, ajuste)
    por_tipo: Vec<(String, i64, i64)>,
    total: i64,
    inact: Vec<Inactividad>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Periodo {
    anio: i32,
    mes: u32,
    miembros: Arc<Vec<Miembro>>,
    acts: Arc<Vec<Actividad>>,
    revisados: HashSet<i64>,
    agg: Arc<HashMap<i64, Agg>>,
    total_vigentes: usize,
}

async fn cargar_base() -> R<Base> {
    let (m, t, h) = futures::join!(crate::api::listar_miembros(), crate::api::listar_tipos_actividad(), crate::api::listar_historial_rangos());
    Ok(Base { miembros: Arc::new(m?), tipos: Arc::new(t?), historial: Arc::new(h.unwrap_or_default()) })
}

async fn cargar_periodo(b: &Base, anio: i32, mes: u32) -> R<Periodo> {
    let (ini, fin) = util::limites_mes(anio, mes);
    let (desde, hasta) = (util::iso(ini), util::iso(fin));
    let (acts, inacs, revs, ajs) = futures::join!(
        de("actividades")
            .select("*")
            .gte("fecha", &desde)
            .lte("fecha", &hasta)
            .or("anulada.eq.false,rechazada.eq.true")
            .order("fecha", false)
            .order("id", false)
            .todos::<Actividad>(),
        de("inactividades").select("*").lte("desde", &hasta).gte("hasta", &desde).order("desde", true).todos::<Inactividad>(),
        de("revisiones_actividad").select("miembro_id").eq("anio", anio).eq("mes", mes).todos::<Revisado>(),
        crate::sb::rest::rpc::<Vec<Ajuste>>("ajustes_planilla", json!({ "p_anio": anio, "p_mes": mes }))
    );
    let mut acts = acts?;
    let inacs = inacs?;
    let revisados: HashSet<i64> = revs.unwrap_or_default().into_iter().map(|r| r.miembro_id).collect();
    let ajustes = ajs.unwrap_or_default();
    acts.sort_by(|a, b| format!("{}{}", b.fecha, b.hora).cmp(&format!("{}{}", a.fecha, a.hora)));

    // Vigentes ese mes: activos, o dados de baja después de que empezó el mes (con el rango que tenían).
    let ingreso_ok = |m: &Miembro| m.fecha_ingreso.as_deref().map(|f| f.is_empty() || f <= hasta.as_str()).unwrap_or(true);
    let miembros: Vec<Miembro> = b
        .miembros
        .iter()
        .filter(|m| (m.activo || m.baja_desde.as_deref().map(|x| !x.is_empty() && x > desde.as_str()).unwrap_or(false)) && ingreso_ok(m))
        .map(|m| miembro_en_fecha(m, &b.historial, &desde))
        .collect();

    let orden_tipo = |t: &str| b.tipos.iter().find(|x| x.id == t).map(|x| x.orden).unwrap_or(99);
    let mut agg: HashMap<i64, Agg> = miembros.iter().map(|m| (m.id, Agg::default())).collect();
    let mut cuenta: HashMap<i64, HashMap<String, i64>> = HashMap::new();
    for (i, a) in acts.iter().enumerate() {
        if a.anulada {
            if a.rechazada {
                for id in &a.participantes {
                    if let Some(x) = agg.get_mut(id) {
                        x.rechazadas.push(i);
                    }
                }
            }
            continue;
        }
        for id in &a.participantes {
            if let Some(x) = agg.get_mut(id) {
                x.acts.push(i);
                *cuenta.entry(*id).or_default().entry(a.tipo.clone()).or_default() += 1;
            }
        }
        for id in a.ayudantes.iter().filter(|id| !a.participantes.contains(id)) {
            if let Some(x) = agg.get_mut(id) {
                x.acts.push(i);
            }
        }
    }
    let mut a_mano: HashMap<i64, HashMap<String, i64>> = HashMap::new();
    for x in ajustes {
        *a_mano.entry(x.miembro_id).or_default().entry(x.tipo).or_default() += x.ajuste.round() as i64;
    }
    for x in inacs.into_iter().filter(|x| !x.cancelada && !x.anulada) {
        if let Some(g) = agg.get_mut(&x.miembro_id) {
            g.inact.push(x);
        }
    }
    for (id, g) in agg.iter_mut() {
        let c = cuenta.remove(id).unwrap_or_default();
        let aj = a_mano.remove(id).unwrap_or_default();
        let computan: i64 = c.iter().filter(|(t, _)| TIPOS_QUE_COMPUTAN.contains(&t.as_str())).map(|(_, n)| n).sum();
        g.total = (computan + aj.values().sum::<i64>()).max(0);
        let mut tipos: Vec<String> = c.keys().chain(aj.keys()).cloned().collect::<HashSet<_>>().into_iter().collect();
        tipos.sort_by_key(|t| (orden_tipo(t), t.clone()));
        g.por_tipo = tipos
            .into_iter()
            .map(|t| {
                let k = aj.get(&t).copied().unwrap_or(0);
                let n = c.get(&t).copied().unwrap_or(0) + k;
                (t, n, k)
            })
            .collect();
    }
    let total_vigentes = acts.iter().filter(|a| !a.anulada).count();
    Ok(Periodo { anio, mes, miembros: Arc::new(miembros), acts: Arc::new(acts), revisados, agg: Arc::new(agg), total_vigentes })
}

// ------------------------------------------------------------------ helpers de vista

fn desplazar(el: &web_sys::Element, block: &str, suave: bool) {
    let o = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&o, &"block".into(), &block.into());
    if suave {
        let _ = js_sys::Reflect::set(&o, &"behavior".into(), &"smooth".into());
    }
    if let Ok(f) = js_sys::Reflect::get(el, &"scrollIntoView".into()).and_then(|f| f.dyn_into::<js_sys::Function>()) {
        let _ = f.call1(el, &o);
    }
}

fn buscar(sel: &str) -> Option<web_sys::Element> {
    util::window().document().and_then(|d| d.query_selector(sel).ok().flatten())
}

/// `lunes, 21 de diciembre` (como `toLocaleDateString('es-AR', { weekday, day, month: 'long' })`).
fn fecha_semana(iso: &str) -> String {
    util::parse_fecha(iso)
        .map(|d| format!("{}, {} de {}", util::DIAS_LARGOS[util::dia_semana(d)], d.day(), nombre_mes(d.month()).to_lowercase()))
        .unwrap_or_default()
}

fn texto_resultado(lista: &[Value]) -> String {
    lista
        .iter()
        .map(|x| {
            let s = |k: &str| x.get(k).map(|v| v.as_str().map(String::from).unwrap_or_else(|| if v.is_null() { String::new() } else { v.to_string() })).unwrap_or_default();
            let g = if s("grado").is_empty() { s("numero") } else { s("grado") };
            let d = s("discord");
            format!("{g} {}{}", s("nombre"), if d.is_empty() { String::new() } else { format!(" (DS: {d})") }).trim().to_string()
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn etiqueta_tipo(id: &str, nombre: String) -> impl IntoView {
    view! { <span class="tag-act" style=format!("--c:{}", config::color_tipo_act(id))>{nombre}</span> }
}

#[derive(Clone, Copy)]
struct Rv {
    base: RwSignal<Option<Base>>,
    per: RwSignal<Option<Periodo>>,
    anio: RwSignal<i32>,
    mes: RwSignal<u32>,
    sel: RwSignal<Option<i64>>,
    act_sel: RwSignal<Option<i64>>,
    filtro: RwSignal<String>,
    cargando: RwSignal<bool>,
    error: RwSignal<Option<String>>,
    generacion: StoredValue<u64>,
    puede: bool,
}

impl Rv {
    fn txt_periodo(&self) -> String {
        format!("{} {}", nombre_mes(self.mes.get_untracked()), self.anio.get_untracked())
    }
    fn tipo_nombre(&self, id: &str) -> String {
        self.base.with_untracked(|b| b.as_ref().and_then(|b| b.tipos.iter().find(|t| t.id == id).map(|t| t.nombre.clone()))).unwrap_or_else(|| id.to_string())
    }
    fn nombre_act(&self, a: &Actividad) -> String {
        let esp = a.especializacion.as_deref().filter(|e| !e.is_empty()).map(|e| format!(" · {}", especializacion(e))).unwrap_or_default();
        format!("{}{esp}", self.tipo_nombre(&a.tipo))
    }
    fn etiqueta(&self, id: i64) -> String {
        let en_per = self.per.with_untracked(|p| p.as_ref().and_then(|p| p.miembros.iter().find(|m| m.id == id).map(|m| format!("{} {}", m.grado(), m.nombre))));
        en_per
            .or_else(|| self.base.with_untracked(|b| b.as_ref().and_then(|b| b.miembros.iter().find(|m| m.id == id).map(|m| format!("{} {}", m.grado(), m.nombre)))))
            .unwrap_or_else(|| format!("#{id}"))
    }
    fn url(&self) {
        let id = self.sel.get_untracked().map(|i| format!("id={i}&")).unwrap_or_default();
        crate::vistas::planillas::reemplazar_url(&format!("#/revision?{id}anio={}&mes={}", self.anio.get_untracked(), self.mes.get_untracked()));
    }
    /// Grupos visibles con la búsqueda actual.
    fn visibles(&self) -> Vec<(&'static str, Vec<Miembro>)> {
        let f = util::para_buscar(self.filtro.get().trim());
        self.per.with(|p| {
            let Some(p) = p else { return vec![] };
            GRUPOS
                .iter()
                .map(|(g, t)| {
                    let mut l: Vec<Miembro> = p
                        .miembros
                        .iter()
                        .filter(|m| {
                            entra(*g, m)
                                && (f.is_empty()
                                    || util::para_buscar(&format!("{} {} {}", m.grado(), m.nombre, m.nombre_iconico.clone().unwrap_or_default())).contains(&f))
                        })
                        .cloned()
                        .collect();
                    l.sort_by(comparar_rango);
                    (*t, l)
                })
                .filter(|(_, l)| !l.is_empty())
                .collect()
        })
    }
}

async fn cargar(rv: Rv, silencioso: bool) {
    let Some(gen) = rv.generacion.try_get_value().map(|g| g + 1) else { return };
    rv.generacion.set_value(gen);
    let (Some(anio), Some(mes)) = (rv.anio.try_get_untracked(), rv.mes.try_get_untracked()) else { return };
    if !silencioso {
        rv.cargando.set(true);
    }
    let base = match rv.base.try_get_untracked().flatten() {
        Some(b) => b,
        None => match cargar_base().await {
            Ok(b) => {
                rv.base.try_set(Some(b.clone()));
                b
            }
            Err(e) => {
                fallo(&e);
                rv.error.try_set(Some(format!("No se pudo cargar: {}", e.mensaje)));
                rv.cargando.try_set(false);
                return;
            }
        },
    };
    let r = cargar_periodo(&base, anio, mes).await;
    if rv.generacion.try_get_value() != Some(gen) {
        return;
    }
    match r {
        Ok(p) => {
            let act = rv.act_sel.try_get_untracked().flatten();
            if act.map(|id| !p.acts.iter().any(|a| a.id == id)).unwrap_or(false) {
                rv.act_sel.try_set(None);
            }
            rv.per.try_set(Some(p));
            rv.error.try_set(None);
        }
        Err(e) => {
            fallo(&e);
            if !silencioso {
                rv.error.try_set(Some(format!("No se pudo cargar: {}", e.mensaje)));
            }
        }
    }
    rv.cargando.try_set(false);
}

fn marcar(rv: Rv, id: i64) {
    let Some(p) = rv.per.get_untracked() else { return };
    let nuevo = !p.revisados.contains(&id);
    let (anio, mes) = (p.anio, p.mes);
    spawn_local(async move {
        match rpc_sin("marcar_revisado", json!({ "p_miembro": id, "p_anio": anio, "p_mes": mes, "p_revisado": nuevo })).await {
            Ok(()) => {
                rv.per.try_update(|p| {
                    if let Some(p) = p.as_mut().filter(|p| p.anio == anio && p.mes == mes) {
                        if nuevo {
                            p.revisados.insert(id);
                        } else {
                            p.revisados.remove(&id);
                        }
                    }
                });
            }
            Err(e) => fallo(&e),
        }
    });
}

fn seleccionar(rv: Rv, id: i64) {
    rv.sel.set(Some(id));
    rv.act_sel.set(None);
    rv.url();
    spawn_local(async move {
        crate::vistas::planillas::tras_dibujar().await;
        if let Some(el) = buscar("#rev-miembros .rev-item.activo") {
            desplazar(&el, "nearest", false);
        }
    });
}

fn mover(rv: Rv, d: i32) {
    let ids: Vec<i64> = rv.visibles().into_iter().flat_map(|(_, l)| l.into_iter().map(|m| m.id)).collect();
    if ids.is_empty() {
        return;
    }
    let i = rv.sel.get_untracked().and_then(|s| ids.iter().position(|x| *x == s));
    let j = match i {
        None => 0,
        Some(i) => (i as i32 + d).clamp(0, ids.len() as i32 - 1) as usize,
    };
    seleccionar(rv, ids[j]);
}

fn cambiar_periodo(rv: Rv, anio: i32, mes: u32) {
    rv.anio.set(anio);
    rv.mes.set(mes);
    rv.act_sel.set(None);
    rv.url();
    spawn_local(cargar(rv, false));
}

// ------------------------------------------------------------------ componente

#[component]
pub fn Revision(ruta: Ruta) -> impl IntoView {
    let a = app();
    let (ha, hm) = {
        let h = util::hoy();
        (h.year(), h.month())
    };
    let anio0 = ruta.param("anio").and_then(|x| x.parse::<i32>().ok()).filter(|x| (2000..=2100).contains(x)).unwrap_or(ha);
    let mes0 = ruta.param("mes").and_then(|x| x.parse::<u32>().ok()).filter(|x| (1..=12).contains(x)).unwrap_or(hm);
    let rv = Rv {
        base: RwSignal::new(None),
        per: RwSignal::new(None),
        anio: RwSignal::new(anio0),
        mes: RwSignal::new(mes0),
        sel: RwSignal::new(ruta.param("id").and_then(|x| x.parse::<i64>().ok()).filter(|x| *x > 0)),
        act_sel: RwSignal::new(None),
        filtro: RwSignal::new(String::new()),
        cargando: RwSignal::new(true),
        error: RwSignal::new(None),
        generacion: StoredValue::new(0),
        puede: a.mi_rango() >= 6 || a.es_admin(),
    };
    spawn_local(cargar(rv, false));
    suscribir_vista(&["actividades", "inactividades", "revisiones_actividad"], move || spawn_local(cargar(rv, true)));
    // Altas, bajas y ascensos: se vuelven a leer los miembros.
    suscribir_vista(&["miembros"], move || {
        rv.base.try_set(None);
        spawn_local(cargar(rv, true));
    });

    // Si la selección no está entre los visibles, se elige el primero.
    Effect::new(move |_| {
        let ids: Vec<i64> = rv.visibles().into_iter().flat_map(|(_, l)| l.into_iter().map(|m| m.id)).collect();
        let s = rv.sel.get_untracked();
        if !ids.is_empty() && !s.map(|s| ids.contains(&s)).unwrap_or(false) {
            rv.sel.set(ids.first().copied());
            rv.act_sel.set(None);
        }
    });

    let resumen = move || {
        rv.per.with(|p| {
            let Some(p) = p else { return String::new() };
            let ids: Vec<i64> = p.miembros.iter().filter(|m| GRUPOS.iter().any(|(g, _)| entra(*g, m))).map(|m| m.id).collect();
            let con = ids.iter().filter(|id| p.agg.get(id).map(|g| g.total > 0).unwrap_or(false)).count();
            let r = ids.iter().filter(|id| p.revisados.contains(id)).count();
            let t = p.total_vigentes;
            format!(
                "{t} actividad{} cargadas en {} {} · {con} de {} con al menos una · {r} revisado{}",
                if t == 1 { "" } else { "es" },
                nombre_mes(p.mes),
                p.anio,
                ids.len(),
                if r == 1 { "" } else { "s" }
            )
        })
    };

    view! {
        <div class="rev-periodo">
            <div class="selector-anio" title="Año">
                <button data-anio="-1" aria-label="Año anterior" on:click=move |_| cambiar_periodo(rv, rv.anio.get_untracked() - 1, rv.mes.get_untracked())>"‹"</button>
                <span id="rev-anio">{move || rv.anio.get()}</span>
                <button data-anio="1" aria-label="Año siguiente" on:click=move |_| cambiar_periodo(rv, rv.anio.get_untracked() + 1, rv.mes.get_untracked())>"›"</button>
            </div>
            <div class="meses rev-meses" id="rev-meses">
                {MESES.iter().enumerate().map(|(i, m)| {
                    let n = i as u32 + 1;
                    let clase = move || {
                        let mut c = String::from("mes");
                        if rv.mes.get() == n {
                            c.push_str(" activo");
                        }
                        if rv.anio.get() == ha && n == hm {
                            c.push_str(" actual");
                        }
                        c
                    };
                    view! { <button class=clase data-mes=n on:click=move |_| cambiar_periodo(rv, rv.anio.get_untracked(), n)>{*m}</button> }
                }).collect_view()}
            </div>
        </div>
        <p class="tenue rev-resumen" id="rev-resumen">{resumen}</p>
        <div class="rev-layout">
            <aside class="rev-lista tarjeta">
                <input class="entrada" id="rev-buscar" type="search" placeholder="Buscar por nombre o rango…" autocomplete="off"
                    prop:value=move || rv.filtro.get() on:input=move |e| rv.filtro.set(valor(&e))
                    on:keydown=move |e: ev::KeyboardEvent| {
                        if e.key() == "ArrowDown" {
                            e.prevent_default();
                            if let Some(l) = buscar("#rev-miembros").and_then(|l| l.dyn_into::<web_sys::HtmlElement>().ok()) {
                                let _ = l.focus();
                            }
                            mover(rv, 1);
                        }
                    }/>
                <div id="rev-miembros" class="rev-miembros" tabindex="0" aria-label="Lista de miembros (usá ↑ y ↓)"
                    on:keydown=move |e: ev::KeyboardEvent| {
                        let k = e.key();
                        if k == "ArrowDown" || k == "ArrowUp" {
                            e.prevent_default();
                            mover(rv, if k == "ArrowDown" { 1 } else { -1 });
                        }
                        if k == " " && rv.puede {
                            if let Some(s) = rv.sel.get_untracked() {
                                e.prevent_default();
                                marcar(rv, s);
                            }
                        }
                    }>
                    {move || lista(rv)}
                </div>
            </aside>
            <section class="rev-detalle tarjeta" id="rev-detalle">{move || detalle(rv)}</section>
            <aside class="rev-panel tarjeta" id="rev-panel">{move || panel(rv)}</aside>
        </div>
    }
}

fn lista(rv: Rv) -> AnyView {
    if rv.per.with(|p| p.is_none()) {
        return ().into_any();
    }
    let grupos = rv.visibles();
    if grupos.is_empty() {
        return view! { <div class="vacio-chico">"Nadie coincide con la búsqueda."</div> }.into_any();
    }
    let (agg, revisados) = rv.per.with(|p| p.as_ref().map(|p| (p.agg.clone(), p.revisados.clone()))).unwrap_or_default();
    let txt = rv.txt_periodo();
    grupos
        .into_iter()
        .map(|(titulo, l)| {
            let rev_n = l.iter().filter(|m| revisados.contains(&m.id)).count();
            let n = l.len();
            let items = l
                .into_iter()
                .map(|m| {
                    let id = m.id;
                    let g = agg.get(&id).cloned().unwrap_or_default();
                    let rev = revisados.contains(&id);
                    let clase = move || {
                        format!(
                            "rev-item {} {} {}",
                            if rv.sel.get() == Some(id) { "activo" } else { "" },
                            if g.total != 0 { "" } else { "cero" },
                            if rev { "revisado" } else { "" }
                        )
                    };
                    let check = if rv.puede {
                        view! {
                            <button class="rev-check" data-revisar=id title={if rev { "Desmarcar como revisado" } else { "Marcar como revisado" }}
                                aria-pressed=rev.to_string()
                                on:click=move |e: ev::MouseEvent| { e.stop_propagation(); marcar(rv, id); }>
                                {if rev { "✓" } else { "" }}
                            </button>
                        }
                        .into_any()
                    } else {
                        view! { <span class="rev-check solo" title={if rev { "Revisado" } else { "Sin revisar" }}>{if rev { "✓" } else { "" }}</span> }.into_any()
                    };
                    let grado = if es_elite_rev(&m) { m.elite().to_string() } else { m.grado().to_string() };
                    view! {
                        <div class=clase data-id=id role="button" on:click=move |_| seleccionar(rv, id)>
                            {check}
                            <span class="rev-grado">{grado}</span>
                            <span class="rev-nombre" title=m.nombre.clone()>{m.nombre.clone()}</span>
                            {(!g.inact.is_empty()).then(|| view! { <span class="rev-inac" title="Tiene un aviso de inactividad en este mes">"☾"</span> })}
                            <span class="rev-n" title=format!("Actividades en {txt}")>{g.total}</span>
                        </div>
                    }
                })
                .collect_view();
            view! {
                <div class="rev-grupo">{titulo}" "<span>{format!("{rev_n}/{n} revisados")}</span></div>
                {items}
            }
        })
        .collect_view()
        .into_any()
}

fn fila_act(rv: Rv, a: &Actividad, m: &Miembro) -> impl IntoView {
    let otros = a.participantes.iter().filter(|id| **id != m.id).count();
    let rol = if a.autor_miembro == Some(m.id) {
        "Organizó"
    } else if a.ayudantes.contains(&m.id) {
        "Ayudó"
    } else {
        "Participó"
    };
    let fecha = util::parse_fecha(&a.fecha).map(|d| d.format("%d/%m").to_string()).unwrap_or_default();
    let aid = a.id;
    let rech = a.rechazada;
    let link = a.link.clone();
    let abrir = move || {
        rv.act_sel.set(Some(aid));
        if util::window().inner_width().ok().and_then(|w| w.as_f64()).map(|w| w <= 1300.0).unwrap_or(false) {
            spawn_local(async move {
                crate::vistas::planillas::tras_dibujar().await;
                if let Some(p) = buscar("#rev-panel") {
                    desplazar(&p, "start", true);
                }
            });
        }
    };
    view! {
        <li class=move || format!("{} {}", if rv.act_sel.get() == Some(aid) { "activa" } else { "" }, if rech { "rechazada" } else { "" })
            data-act=aid tabindex="0"
            on:click=move |_| abrir()
            on:keydown={move |e: ev::KeyboardEvent| if e.key() == "Enter" { abrir() }}>
            <span class="rev-fecha">{fecha}{(!a.hora.is_empty()).then(|| view! { <small>{a.hora.clone()}</small> })}</span>
            <span class="rev-act-info">
                {etiqueta_tipo(&a.tipo, rv.nombre_act(a))}
                <small>
                    {rol}{(otros > 0).then(|| format!(" · con {otros} más"))}
                    {rech.then(|| view! { " · "<b class="txt-peligro">"Rechazada"</b> })}
                </small>
            </span>
            {util::url_segura(&link).then(|| view! {
                <a class="btn chico" href=link.clone() target="_blank" rel="noopener noreferrer" data-sin-abrir
                    on:click=|e: ev::MouseEvent| e.stop_propagation()>"Ver informe en Discord ↗"</a>
            })}
        </li>
    }
}

fn detalle(rv: Rv) -> AnyView {
    if let Some(e) = rv.error.get() {
        return view! { <div class="vacio-chico">{e}</div> }.into_any();
    }
    if rv.cargando.get() {
        return view! { <div class="vacio-chico">"Cargando…"</div> }.into_any();
    }
    let sel = rv.sel.get();
    let Some((m, g, rev, acts)) = rv.per.with(|p| {
        p.as_ref().and_then(|p| {
            let m = p.miembros.iter().find(|m| Some(m.id) == sel)?.clone();
            Some((m.clone(), p.agg.get(&m.id).cloned().unwrap_or_default(), p.revisados.contains(&m.id), p.acts.clone()))
        })
    }) else {
        return view! { <div class="vacio-chico">"Elegí a alguien de la lista."</div> }.into_any();
    };
    let txt = rv.txt_periodo();
    let n_real = g.total;
    let elite = m.elite().to_string();
    let inicial = m.nombre.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into());
    let titulo = format!("{}{}", if es_elite_rev(&m) { String::new() } else { format!("{} ", m.grado()) }, m.nombre);
    let chips = if g.por_tipo.is_empty() {
        view! { <span class="tenue">"Sin actividades"</span> }.into_any()
    } else {
        g.por_tipo
            .iter()
            .map(|(t, n, k)| {
                let nombre = rv.tipo_nombre(t);
                if TIPOS_QUE_COMPUTAN.contains(&t.as_str()) {
                    let mano = (*k != 0).then(|| {
                        view! { " "<small class="tenue" title="Diferencia por cambios hechos a mano en la planilla">{format!("({}{k} a mano)", if *k > 0 { "+" } else { "" })}</small> }
                    });
                    view! { <span>{format!("{nombre} ")}<b>{*n}</b>{mano}</span> }.into_any()
                } else {
                    view! { <span class="tenue" title="No suma en la actividad total">{format!("{nombre} ")}<b>{*n}</b>" · no cuenta"</span> }.into_any()
                }
            })
            .collect_view()
            .into_any()
    };
    let mid = m.id;
    let marcar_btn = if rv.puede {
        Some(
            view! {
                <button class={if rev { "btn  rev-marcar" } else { "btn primario rev-marcar" }} data-revisar=mid on:click=move |_| marcar(rv, mid)>
                    {if rev { "✓ Revisado · desmarcar" } else { "Marcar como revisado" }}
                </button>
            }
            .into_any(),
        )
    } else if rev {
        Some(view! { <p class="txt-ok" style="margin:0 0 10px">"✓ Revisado"</p> }.into_any())
    } else {
        None
    };
    let avisos = (!g.inact.is_empty()).then(|| {
        view! {
            <div class="rev-avisos">
                {g.inact.iter().map(|x| {
                    let link = x.link.clone();
                    view! {
                        <div>
                            "☾ "<strong>{nombre_tipo(&x.tipo)}</strong>
                            {format!(" del {} al {}", fecha_es(&x.desde), fecha_es(&x.hasta))}
                            {util::url_segura(&link).then(|| view! { " · "<a href=link.clone() target="_blank" rel="noopener noreferrer">"Ver aviso ↗"</a> })}
                        </div>
                    }
                }).collect_view()}
            </div>
        }
    });
    let desglose = if g.acts.is_empty() {
        view! { <div class="vacio-chico">{format!("Sin actividades registradas en {txt}.")}</div> }.into_any()
    } else {
        view! { <ul class="rev-acts">{g.acts.iter().map(|i| fila_act(rv, &acts[*i], &m)).collect_view()}</ul> }.into_any()
    };
    let rechazadas = (!g.rechazadas.is_empty()).then(|| {
        view! {
            <h3 class="rev-sub">"Rechazadas "<span class="tenue">"(no suman)"</span></h3>
            <ul class="rev-acts">{g.rechazadas.iter().map(|i| fila_act(rv, &acts[*i], &m)).collect_view()}</ul>
        }
    });
    let grupo = titulo_grupo(&m);
    view! {
        <div class="rev-cab">
            <div class="perfil-avatar rev-avatar">{inicial}</div>
            <div style="flex:1;min-width:0">
                <div class={if rev { "rev-titulo revisado" } else { "rev-titulo " }}>
                    {titulo}
                    {nombre_elite(&elite).map(|n| view! { " "<span class="etiqueta admin" title=n>{elite.clone()}</span> })}
                </div>
                <div class="tenue" style="font-size:12.5px">
                    {grupo}
                    {m.discord_id.clone().filter(|d| !d.is_empty()).map(|d| view! { " · "<span class="mono">{d}</span> })}
                </div>
            </div>
            <a class="btn chico" href=format!("#/perfil?id={mid}")>"Perfil →"</a>
        </div>
        <div class="rev-total">
            <div class="rev-total-izq">
                <span class="rev-total-n">{n_real}</span>
                <span class="dato-etiqueta">{format!("actividad{}", if n_real == 1 { "" } else { "es" })}<br/>{format!("en {txt}")}</span>
            </div>
            <div class="rev-total-tipos">{chips}</div>
        </div>
        {marcar_btn}
        {avisos}
        <h3 class="rev-sub">"Desglose"</h3>
        {desglose}
        {rechazadas}
    }
    .into_any()
}

fn panel(rv: Rv) -> AnyView {
    let aid = rv.act_sel.get();
    let Some(a) = rv.per.with(|p| p.as_ref().and_then(|p| p.acts.iter().find(|a| Some(a.id) == aid).cloned())) else {
        return view! { <h3>"Actividad"</h3><div class="vacio-chico">"Tocá una actividad del desglose para ver su información."</div> }.into_any();
    };
    let lista_ids = move |ids: &[i64]| -> AnyView {
        if ids.is_empty() {
            view! { <span class="tenue">"—"</span> }.into_any()
        } else {
            ids.iter().map(|id| view! { <span class="chip-acomp">{rv.etiqueta(*id)}</span>" " }).collect_view().into_any()
        }
    };
    let dato = |t: &'static str, v: AnyView| view! { <div class="rev-dato"><span class="dato-etiqueta">{t}</span><div>{v}</div></div> };
    let r = a.resultados.clone().unwrap_or(Value::Null);
    let lista_res = |k: &str| r.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    let texto_res = |k: &str| r.get(k).map(|v| v.as_str().map(String::from).unwrap_or_else(|| if v.is_null() { String::new() } else { v.to_string() })).unwrap_or_default();
    let acomp: Vec<i64> = a.participantes.iter().copied().filter(|id| Some(*id) != a.autor_miembro).collect();
    let pasaron = lista_res("pasaron");
    let no_pasaron = lista_res("no_pasaron");
    let staff = staff_de(a.resultados.as_ref());
    let lugar = texto_res("lugar");
    let duracion = r.get("duracion").and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))).filter(|d| *d != 0.0);
    let consistio = texto_res("consistio");
    let vip = texto_res("vip");
    let obs = texto_res("observaciones");
    let nombre = rv.nombre_act(&a);
    let link = a.link.clone();
    let nombre2 = nombre.clone();
    let a2 = a.clone();
    let rechazar = move || abrir_rechazo(rv, a2.clone(), nombre2.clone());
    let nombre3 = nombre.clone();
    let id = a.id;
    let restaurar = move || {
        let n = nombre3.clone();
        spawn_local(async move {
            if !confirmar("Restaurar actividad", &format!("\"{n}\" vuelve a sumar en las planillas."), "Restaurar").await {
                return;
            }
            match rpc_sin("restaurar_actividad", json!({ "p_id": id })).await {
                Ok(()) => {
                    aviso("Actividad restaurada.");
                    cargar(rv, true).await;
                }
                Err(e) => fallo(&e),
            }
        });
    };
    view! {
        <div class="rev-panel-cab">{etiqueta_tipo(&a.tipo, nombre.clone())}{a.rechazada.then(|| view! { <span class="pastilla mal">"Rechazada"</span> })}</div>
        {dato("Fecha", format!("{}{}", fecha_semana(&a.fecha), if a.hora.is_empty() { String::new() } else { format!(" · {}", a.hora) }).into_any())}
        {dato("Cargada por", a.autor_miembro.map(|x| rv.etiqueta(x)).unwrap_or_else(|| "—".into()).into_any())}
        {dato("Con", lista_ids(&acomp))}
        {(!a.ayudantes.is_empty()).then(|| dato("Ayudantes", lista_ids(&a.ayudantes)))}
        {(!pasaron.is_empty()).then(|| dato("Ingresaron", texto_resultado(&pasaron).into_any()))}
        {(!no_pasaron.is_empty()).then(|| dato("No ingresaron", texto_resultado(&no_pasaron).into_any()))}
        {(!staff.is_empty()).then(|| dato("Staff", staff.clone().into_any()))}
        {(!lugar.is_empty()).then(|| dato("Lugar", lugar.clone().into_any()))}
        {duracion.map(|d| dato("Duración", format!("{} min", util::formato_num(d)).into_any()))}
        {(!consistio.is_empty()).then(|| dato("Consistió", view! { <span style="white-space:pre-wrap">{consistio.clone()}</span> }.into_any()))}
        {(!vip.is_empty()).then(|| dato("Ayudante (VIP)", vip.clone().into_any()))}
        {(!obs.is_empty()).then(|| dato("Observaciones", obs.clone().into_any()))}
        {(!a.notas.is_empty()).then(|| dato(
            if a.tipo.starts_with("try_") { "Observación" } else { "Notas" },
            view! { <span style="white-space:pre-wrap">{a.notas.clone()}</span> }.into_any(),
        ))}
        {dato("Registrada el", { let t = fecha_hora_es(&a.creado_en); if t.is_empty() { "—".to_string() } else { t } }.into_any())}
        {a.rechazada.then(|| dato("Motivo del rechazo", match a.rechazo_motivo.clone().filter(|m| !m.is_empty()) {
            Some(m) => m.into_any(),
            None => view! { <span class="tenue">"Sin motivo"</span> }.into_any(),
        }))}
        <div class="rev-panel-acc">
            {util::url_segura(&link).then(|| view! { <a class="btn" href=link.clone() target="_blank" rel="noopener noreferrer">"Ver informe en Discord ↗"</a> })}
            {rv.puede.then(|| if a.rechazada {
                view! { <button class="btn" data-restaurar=id on:click=move |_| restaurar()>"Restaurar actividad"</button> }.into_any()
            } else {
                view! { <button class="btn peligro" data-rechazar=id on:click=move |_| rechazar()>"Rechazar actividad"</button> }.into_any()
            })}
        </div>
        {(rv.puede && !a.rechazada).then(|| view! {
            <p class="ayuda" style="margin:0">
                "Rechazar sirve para una actividad mal cargada o que no debe contar: deja de sumar en las planillas de todos los que figuran en ella."
            </p>
        })}
    }
    .into_any()
}

fn abrir_rechazo(rv: Rv, a: Actividad, nombre: String) {
    let n = (a.participantes.len() + a.ayudantes.len()) as i64;
    let fecha = util::parse_fecha(&a.fecha).map(util::fecha_corta).unwrap_or_default();
    let tipo = a.tipo.clone();
    let id = a.id;
    abrir_modal("Rechazar actividad", "", move || {
        let motivo = RwSignal::new(String::new());
        let enviando = RwSignal::new(false);
        let enviar = move |e: ev::SubmitEvent| {
            e.prevent_default();
            if enviando.get_untracked() {
                return;
            }
            enviando.set(true);
            let m = motivo.get_untracked().trim().to_string();
            spawn_local(async move {
                match rpc_sin("rechazar_actividad", json!({ "p_id": id, "p_motivo": m })).await {
                    Ok(()) => {
                        cerrar_modal();
                        aviso("Actividad rechazada: ya no suma.");
                        cargar(rv, true).await;
                    }
                    Err(e) => {
                        fallo(&e);
                        enviando.try_set(false);
                    }
                }
            });
        };
        view! {
            <form id="form-rechazo" on:submit=enviar>
                <p style="margin:0 0 12px">
                    {etiqueta_tipo(&tipo, nombre.clone())}
                    {format!(" del {fecha}. Deja de sumar en las planillas de {}.", util::plural(n, "persona", "personas"))}
                </p>
                <label class="campo">
                    <span>"Motivo "<small class="tenue">"(opcional)"</small></span>
                    <textarea name="motivo" maxlength="300" placeholder="Ej.: informe duplicado, no corresponde a este tipo, faltan pruebas…"
                        on:input=move |e| motivo.set(valor(&e))></textarea>
                </label>
                <div class="modal-pie">
                    <button type="button" class="btn" data-cancelar on:click=move |_| cerrar_modal()>"Cancelar"</button>
                    <button class="btn peligro" disabled=move || enviando.get()>"Rechazar"</button>
                </div>
            </form>
        }
        .into_any()
    });
}
