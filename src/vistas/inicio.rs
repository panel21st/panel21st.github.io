//! Inicio y Anuncios (lectura).
//!
//! Mejoras respecto del original (spec B §14):
//! - La firma del anuncio principal ahora sale con retrato y rango (el original perdía los datos por una coma de más).
//! - "Hoy", "mañana" y "ya terminó" se calculan en hora de España sincronizada con el servidor.
//! - Menos datos: personas con solo las columnas necesarias, actividades del mes ya filtradas en el servidor
//!   (sin tope de 10 000) y sin bajar el historial completo del miembro.
//! - "Tu actividad en {mes}" cuenta lo mismo que el Top 3 (actividades que computan + ajustes de planilla).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};
use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use serde_json::json;

use crate::estado::{self, app};
use crate::modelos::{Actividad, Anuncio, Evento, Miembro, TipoActividad};
use crate::sb::realtime;
use crate::sb::rest::{de, rpc};
use crate::sb::Error;
use crate::ui::anuncio::{abrir_anuncio, degradado, fecha_anuncio, foto_segura, texto_plano, Banner, Firma, Tam};
use crate::ui::retrato::retrato_de;
use crate::ui::Vacio;
use crate::util::{self, fecha_corta_str, fecha_hora, fecha_larga_sin_anio, iso, nombre_mes, norm_hora, parse_fecha, plural, DIAS, DIAS_LARGOS};

/// Lo único que cuenta como actividad en el total (igual que la base y Revisión de actividad).
pub const TIPOS_QUE_COMPUTAN: [&str; 6] = ["try_bu", "ent_bu", "ent_21", "ent_esp", "rol_pj", "minirol"];
/// Especialización de las trys de especialización.
pub fn nombre_especializacion(e: &str) -> &str {
    match e {
        "ASE" => "Asalto",
        "APE" => "Apoyo",
        "RNE" => "Reconocimiento",
        x => x,
    }
}

// ------------------------------------------------------------------ datos compartidos (firmas de anuncios)

const COLS_PERSONA: &str = "id,nombre,grado,categoria,elite,nombre_iconico,modelo,activo";

/// Legión + tropas, solo con las columnas que hacen falta para nombres, firmas y retratos.
pub async fn personas_livianas() -> Result<Vec<Miembro>, Error> {
    let (m, t) = futures::join!(
        de("miembros").select(COLS_PERSONA).order("id", true).todos::<Miembro>(),
        de("tropas").select(COLS_PERSONA).order("id", true).todos::<Miembro>()
    );
    let mut m = m?;
    let mut t = t.unwrap_or_default();
    for x in &mut t {
        x.tropa = true;
    }
    m.extend(t);
    Ok(m)
}

type Firmas = (Arc<HashMap<i64, Miembro>>, Arc<HashSet<i64>>);

thread_local! {
    /// (perfil, momento, personas). Se descarta si cambia la cuenta o pasan 5 minutos.
    static CACHE_FIRMAS: RefCell<Option<(String, f64, Arc<HashMap<i64, Miembro>>)>> = const { RefCell::new(None) };
}

fn guardar_firmas(m: Arc<HashMap<i64, Miembro>>) {
    let yo = app().mi_perfil_id();
    CACHE_FIRMAS.with(|c| *c.borrow_mut() = Some((yo, js_sys::Date::now(), m)));
}

/// Miembros (para las firmas) e ids de la BU actual. Cacheado 5 minutos por cuenta.
pub async fn firmas() -> Firmas {
    let yo = app().mi_perfil_id();
    let cache = CACHE_FIRMAS.with(|c| c.borrow().clone());
    let ids = estado::ids_bu().await;
    if let Some((p, t, m)) = cache {
        if p == yo && js_sys::Date::now() - t < 5.0 * 60_000.0 {
            return (m, ids);
        }
    }
    match personas_livianas().await {
        Ok(l) => {
            let m: Arc<HashMap<i64, Miembro>> = Arc::new(l.into_iter().map(|x| (x.id, x)).collect());
            guardar_firmas(m.clone());
            (m, ids)
        }
        Err(_) => (Arc::new(HashMap::new()), ids),
    }
}

/// Abre un anuncio en el modal (busca antes las firmas).
pub fn abrir_anuncio_cargando(a: Anuncio) {
    spawn_local(async move {
        let (m, ids) = firmas().await;
        abrir_anuncio(a, m, ids);
    });
}

/// Fondo para la muestra de color de los anuncios chicos.
fn fondo_anuncio(a: &Anuncio) -> String {
    match a.foto.as_deref().filter(|f| foto_segura(f)) {
        Some(f) => format!("url('{f}') center 30% / cover no-repeat"),
        None => degradado(&a.fondo),
    }
}

// ------------------------------------------------------------------ calendario (helpers)

/// Cuándo termina un evento: a su hora de fin (si es menor que la de inicio, al día siguiente); si no tiene, al final del día.
pub fn termino_evento(e: &Evento, ahora: NaiveDateTime) -> bool {
    let Some(f) = parse_fecha(&e.fecha) else { return false };
    let hora_fin = e.hora_fin.as_deref().map(str::trim).filter(|h| {
        let (a, b) = h.split_once(':').unwrap_or(("", ""));
        (1..=2).contains(&a.len()) && b.len() == 2 && a.chars().chain(b.chars()).all(|c| c.is_ascii_digit())
    });
    let fin = hora_fin.and_then(norm_hora).unwrap_or_else(|| "23:59".into());
    let Some(mut d) = fecha_hora(f, &fin) else { return false };
    if let (Some(_), Some(h)) = (hora_fin, e.hora.as_deref().filter(|h| !h.trim().is_empty())) {
        let ini = norm_hora(h).unwrap_or_else(|| h.to_string());
        if fin <= ini {
            d += Duration::days(1);
        }
    }
    d < ahora
}

/// "Capacitación élite (Asalto)"
pub fn nombre_tipo_evento(e: &Evento) -> String {
    let t = e.tipo.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| "Actividad".into());
    match e.especialidad.as_deref().and_then(|x| crate::config::ESPECIALIDADES_CAP.iter().find(|(k, _)| *k == x)) {
        Some((_, n)) => format!("{t} ({n})"),
        None => t,
    }
}

/// "lunes 21 de diciembre"
fn dia_largo(d: NaiveDate) -> String {
    format!("{} {} de {}", DIAS_LARGOS[util::dia_semana(d)], d.day(), nombre_mes(d.month()).to_lowercase())
}

// ------------------------------------------------------------------ INICIO

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct AjustePlanilla {
    miembro_id: i64,
    #[allow(dead_code)]
    tipo: String,
    ajuste: f64,
}

#[derive(Clone)]
struct DatosInicio {
    personas: Arc<HashMap<i64, Miembro>>,
    ids_bu: Arc<HashSet<i64>>,
    eventos: Vec<Evento>,
    anuncios: Vec<Anuncio>,
    tipos: HashMap<String, String>,
    ultimas: Vec<Actividad>,
    try_bu: Option<Actividad>,
    del_mes: Vec<Actividad>,
    ajustes: Vec<AjustePlanilla>,
}

async fn cargar_inicio() -> Result<DatosInicio, Error> {
    let hoy = util::hoy();
    let (ini_mes, fin_mes) = util::limites_mes(hoy.year(), hoy.month());
    let (desde, hasta) = (iso(hoy), iso(hoy + Duration::days(30)));
    let (personas, eventos, anuncios, tipos, ultimas, try_bu, del_mes, ajustes, ids_bu) = futures::join!(
        personas_livianas(),
        crate::api::listar_eventos(&desde, &hasta),
        crate::api::listar_anuncios(3),
        de("tipos_actividad").select("id,nombre").order("orden", true).get::<TipoActividad>(),
        de("actividades").select("*").eq("anulada", false).order("creado_en", false).limit(7).get::<Actividad>(),
        de("actividades").select("*").eq("anulada", false).eq("tipo", "try_bu").order("fecha", false).order("creado_en", false).uno::<Actividad>(),
        // Solo lo que computa, ya filtrado en el servidor y sin tope (el original cortaba en 10 000 y filtraba acá).
        de("actividades")
            .select("id,tipo,participantes")
            .gte("fecha", iso(ini_mes))
            .lte("fecha", iso(fin_mes))
            .eq("anulada", false)
            .eq("rechazada", false)
            .en("tipo", &TIPOS_QUE_COMPUTAN)
            .order("id", true)
            .todos::<Actividad>(),
        rpc::<Vec<AjustePlanilla>>("ajustes_planilla", json!({ "p_anio": hoy.year(), "p_mes": hoy.month() })),
        estado::ids_bu(),
    );
    let personas: Arc<HashMap<i64, Miembro>> = Arc::new(personas?.into_iter().map(|m| (m.id, m)).collect());
    guardar_firmas(personas.clone());
    Ok(DatosInicio {
        personas,
        ids_bu,
        eventos: eventos?,
        anuncios: anuncios?,
        tipos: tipos?.into_iter().map(|t| (t.id, t.nombre)).collect(),
        ultimas: ultimas?,
        try_bu: try_bu?,
        del_mes: del_mes.unwrap_or_default(),
        ajustes: ajustes.unwrap_or_default(),
    })
}

#[component]
pub fn Inicio() -> impl IntoView {
    let datos = RwSignal::new(None::<Result<DatosInicio, Error>>);
    spawn_local(async move {
        let r = cargar_inicio().await;
        datos.try_set(Some(r));
    });
    move || match datos.get() {
        None => view! { <Vacio texto="Cargando…"/> }.into_any(),
        Some(Err(e)) => {
            crate::ui::fallo(&e);
            view! { <Vacio texto=format!("No se pudo cargar el inicio: {}", e.mensaje)/> }.into_any()
        }
        Some(Ok(d)) => pintar_inicio(d),
    }
}

/// "GRADO Nombre" de una persona (o "Desconocido").
fn quien(p: &HashMap<i64, Miembro>, id: i64) -> String {
    p.get(&id).map(|x| format!("{} {}", x.grado(), x.nombre)).unwrap_or_else(|| "Desconocido".into())
}

fn nombres(p: &HashMap<i64, Miembro>, ids: &[i64]) -> AnyView {
    if ids.is_empty() {
        return view! { <span class="tenue">"—"</span> }.into_any();
    }
    ids.iter().map(|id| quien(p, *id)).collect::<Vec<_>>().join(", ").into_any()
}

fn etiqueta_tipo_act(id: &str, nombre: String) -> impl IntoView {
    view! { <span class="tag-act" style=format!("--c:{}", crate::config::color_tipo_act(id))>{nombre}</span> }
}

fn pintar_inicio(d: DatosInicio) -> AnyView {
    let a = app();
    let ahora = util::ahora_es();
    let hoy = ahora.date();
    let (hoy_iso, maniana_iso, en7) = (iso(hoy), iso(hoy + Duration::days(1)), iso(hoy + Duration::days(7)));
    let mi_id = a.mi_miembro_id();
    let personas = d.personas.clone();
    let ids_bu = d.ids_bu.clone();
    let mes_min = nombre_mes(hoy.month()).to_lowercase();
    let tipo_nombre = |id: &str| d.tipos.get(id).cloned().unwrap_or_else(|| id.to_string());
    let nombre_act = |x: &Actividad| {
        tipo_nombre(&x.tipo)
            + &x.especializacion.as_deref().filter(|e| !e.is_empty()).map(|e| format!(" · {}", nombre_especializacion(e))).unwrap_or_default()
    };
    let dia_corto = |f: &str| parse_fecha(f).map(|x| format!("{} {}/{}", DIAS[util::dia_semana(x)], x.day(), x.month())).unwrap_or_default();

    // ---------- Próximas actividades (no terminadas), ordenadas por fecha + hora (sin hora al final del día)
    let mut proximas: Vec<Evento> = d.eventos.iter().filter(|e| !termino_evento(e, ahora)).cloned().collect();
    let clave = |e: &Evento| format!("{}{}", e.fecha, e.hora.clone().filter(|h| !h.is_empty()).unwrap_or_else(|| "99".into()));
    proximas.sort_by_key(clave);
    let n_hoy = proximas.iter().filter(|e| e.fecha == hoy_iso).count();
    let n_semana = proximas.iter().filter(|e| e.fecha < en7).count();

    // ---------- Top 3 del mes (lo que cuenta para el total + ajustes manuales de las planillas)
    let mut cuentas: HashMap<i64, f64> = HashMap::new();
    for x in &d.del_mes {
        for id in &x.participantes {
            *cuentas.entry(*id).or_default() += 1.0;
        }
    }
    for x in &d.ajustes {
        *cuentas.entry(x.miembro_id).or_default() += x.ajuste;
    }
    let mis_del_mes = mi_id.and_then(|id| cuentas.get(&id).copied()).unwrap_or(0.0).max(0.0) as i64;
    let mut top: Vec<(i64, i64)> = cuentas.iter().filter(|(id, n)| personas.contains_key(id) && **n > 0.0).map(|(id, n)| (*id, *n as i64)).collect();
    top.sort_by(|x, y| y.1.cmp(&x.1).then_with(|| crate::modelos::comparar_nombres(&personas[&x.0].nombre, &personas[&y.0].nombre)));
    top.truncate(3);
    let max_top = top.first().map(|x| x.1).unwrap_or(1).max(1);

    // ---------- Hero
    let hola = match mi_id.and_then(|id| personas.get(&id)) {
        Some(m) => m.nombre.clone(),
        None => a.perfil.with_untracked(|p| p.as_ref().map(|p| p.nombre.clone()).unwrap_or_default()),
    };
    let stat = |n: String, t: String, href: &'static str| view! { <a class="inicio-stat" href=href><b>{n}</b><span>{t}</span></a> };
    let hero = view! {
        <section class="inicio-hero">
            <div class="inicio-hola">
                <h2>{format!("Hola, {hola}")}</h2>
                <span>{fecha_larga_sin_anio(hoy)}</span>
            </div>
            <div class="inicio-stats">
                {stat(n_hoy.to_string(), if n_hoy == 1 { "actividad hoy".into() } else { "actividades hoy".into() }, "#/calendario")}
                {stat(n_semana.to_string(), "en los próximos 7 días".into(), "#/calendario")}
                {mi_id.map(|_| stat(mis_del_mes.to_string(), format!("tu actividad en {mes_min}"), "#/perfil"))}
            </div>
        </section>
    };

    // ---------- Anuncios
    let html_anuncios = if let Some((principal, otros)) = d.anuncios.split_first() {
        let p2 = principal.clone();
        let (pm, pi) = (personas.clone(), ids_bu.clone());
        let abrir_p = move |e: ev::MouseEvent| {
            e.prevent_default();
            abrir_anuncio(p2.clone(), pm.clone(), pi.clone());
        };
        let extra = view! {
            <p class="anuncio-banner-texto">{texto_plano(&principal.cuerpo)}</p>
            <span class="anuncio-banner-meta">
                <Firma anuncio=principal.clone() miembros=personas.clone() ids_bu=ids_bu.clone() chica=true/>
                <span>{fecha_anuncio(principal)}</span>
            </span>
        }
        .into_any();
        let otros = otros
            .iter()
            .map(|x| {
                let meta = format!(
                    "{}{}{}",
                    x.autor_nombre,
                    if x.autor_nombre.is_empty() { "" } else { " · " },
                    fecha_corta_str(&x.creado_en)
                );
                let (x2, pm, pi) = (x.clone(), personas.clone(), ids_bu.clone());
                view! {
                    <a class="anuncio-otro" href="#/anuncios" data-anuncio=x.id on:click=move |e: ev::MouseEvent| {
                        e.prevent_default();
                        abrir_anuncio(x2.clone(), pm.clone(), pi.clone());
                    }>
                        <span class="anc-muestra" style=format!("background:{}", fondo_anuncio(x))></span>
                        <span class="anuncio-otro-tit">{x.titulo.clone()}</span>
                        <span class="dato-etiqueta">{meta}</span>
                    </a>
                }
            })
            .collect_view();
        view! {
            <a class="anuncio-principal" href="#/anuncios" data-anuncio=principal.id on:click=abrir_p>
                <Banner anuncio=principal.clone() tam=Tam::Inicio extra=extra/>
            </a>
            {otros}
        }
        .into_any()
    } else {
        view! { <div class="vacio-chico">"No hay anuncios."</div> }.into_any()
    };

    // ---------- Última Try BU
    let html_try = d.try_bu.as_ref().map(|t| {
        let res = t.resultados.clone().unwrap_or_default();
        let pasaron = res.get("pasaron").and_then(|v| v.as_array()).map(|v| v.len()).unwrap_or(0);
        let staff = [
            if res.get("hceu").and_then(|v| v.as_bool()).unwrap_or(false) { "HCEU".to_string() } else { String::new() },
            res.get("staff").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" y ");
        let fecha = parse_fecha(&t.fecha).map(fecha_larga_sin_anio).unwrap_or_default();
        let link = Some(t.link.clone()).filter(|l| util::url_segura(l));
        view! {
            <section class="tarjeta inicio-bloque inicio-trybu" style=format!("--c:{}", crate::config::color_tipo_act("try_bu"))>
                <div class="trybu-cab">
                    <div>
                        <span class="trybu-sobre">"Última Try BU"</span>
                        <h3>{fecha}{(!t.hora.is_empty()).then(|| view! { " "<small>{format!("· {}", t.hora)}</small> })}</h3>
                    </div>
                    {link.map(|l| view! { <a class="btn chico" href=l target="_blank" rel="noopener noreferrer">"Ver informe ↗"</a> })}
                </div>
                <div class="trybu-cuerpo">
                    <div class="trybu-gente">
                        <div class="reciente-quien"><span>"Organizadores"</span><div>{nombres(&personas, &t.participantes)}</div></div>
                        <div class="reciente-quien"><span>"Ayudantes"</span><div>{
                            if t.ayudantes.is_empty() { view! { <span class="tenue">"Ninguno"</span> }.into_any() } else { nombres(&personas, &t.ayudantes) }
                        }</div></div>
                        {(!staff.is_empty()).then(|| view! { <div class="reciente-quien"><span>"Staff"</span><div>{staff.clone()}</div></div> })}
                    </div>
                    <div class="trybu-res">
                        <div class="trybu-num ok"><b>{pasaron}</b><span>"Ingresaron"</span></div>
                    </div>
                </div>
            </section>
        }
    });

    // ---------- Agenda: máximo 8, agrupadas por día
    const MAX_AGENDA: usize = 8;
    let en_agenda: Vec<&Evento> = proximas.iter().take(MAX_AGENDA).collect();
    let mut dias: Vec<String> = vec![];
    for e in &en_agenda {
        if !dias.contains(&e.fecha) {
            dias.push(e.fecha.clone());
        }
    }
    let html_agenda = if en_agenda.is_empty() {
        view! { <div class="vacio-chico">"No hay actividades programadas en los próximos 30 días."</div> }.into_any()
    } else {
        let grupos = dias
            .iter()
            .map(|f| {
                let largo = parse_fecha(f).map(dia_largo).unwrap_or_default();
                let titulo = if *f == hoy_iso {
                    view! { "Hoy "<small>{largo}</small> }.into_any()
                } else if *f == maniana_iso {
                    view! { "Mañana "<small>{largo}</small> }.into_any()
                } else {
                    largo.into_any()
                };
                let items = en_agenda
                    .iter()
                    .filter(|e| e.fecha == *f)
                    .map(|e| {
                        let hora = e.hora.clone().filter(|h| !h.is_empty()).unwrap_or_else(|| "—".into());
                        let color = crate::config::color_tipo(e.tipo.as_deref().unwrap_or(""));
                        view! {
                            <a class="agenda-item" href="#/calendario" style=format!("--c:{color}")>
                                <span class="agenda-hora">{hora}{e.hora_fin.clone().filter(|h| !h.is_empty()).map(|h| view! { <small>{h}</small> })}</span>
                                <span class="agenda-info"><strong>{e.titulo.clone()}</strong><small>{nombre_tipo_evento(e)}</small></span>
                            </a>
                        }
                    })
                    .collect_view();
                view! { <div class="agenda-dia">{titulo}</div>{items} }
            })
            .collect_view();
        let mas = (proximas.len() > MAX_AGENDA)
            .then(|| view! { <a class="agenda-mas" href="#/calendario">{format!("+{} más en el calendario", proximas.len() - MAX_AGENDA)}</a> });
        view! { {grupos}{mas} }.into_any()
    };

    // ---------- Actividad reciente (sin la Try BU de arriba)
    let try_id = d.try_bu.as_ref().map(|t| t.id);
    let lista: Vec<&Actividad> = d.ultimas.iter().filter(|x| Some(x.id) != try_id).take(4).collect();
    let html_recientes = if lista.is_empty() {
        view! { <div class="vacio-chico">"Todavía no hay actividades registradas."</div> }.into_any()
    } else {
        let items = lista
            .iter()
            .map(|x| {
                let cuando = format!("{}{}", dia_corto(&x.fecha), if x.hora.is_empty() { String::new() } else { format!(" · {}", x.hora) });
                view! {
                    <li>
                        <div class="reciente-cab">{etiqueta_tipo_act(&x.tipo, nombre_act(x))}<span class="dato-etiqueta">{cuando}</span></div>
                        <div class="reciente-quien"><span>"Realizadores"</span>{nombres(&personas, &x.participantes)}</div>
                        {(!x.ayudantes.is_empty()).then(|| view! { <div class="reciente-quien"><span>"Ayudantes"</span>{nombres(&personas, &x.ayudantes)}</div> })}
                    </li>
                }
            })
            .collect_view();
        view! { <ul class="reciente-lista">{items}</ul> }.into_any()
    };

    // ---------- Más activos del mes
    let html_top = if top.is_empty() {
        view! { <div class="vacio-chico">"Todavía nadie registró actividades que cuenten este mes."</div> }.into_any()
    } else {
        let items = top
            .iter()
            .enumerate()
            .map(|(i, (id, n))| {
                let p = &personas[id];
                let r = retrato_de(p, &ids_bu);
                let nombre = format!("{} {}", p.grado(), p.nombre);
                let ancho = ((*n as f64 / max_top as f64 * 100.0).round() as i64).max(4);
                view! {
                    <li class="top-item" title=format!("{nombre}: {} en total", plural(*n, "actividad", "actividades"))>
                        <span class=format!("top-pos p{}", i + 1)>{i + 1}</span>
                        <span class=format!("top-retrato {}", r.clave)><img src=r.src alt="" decoding="async"/></span>
                        <div class="top-cuerpo">
                            <div class="top-nombre"><a class="link-perfil" href=format!("#/perfil?id={id}")>{nombre.clone()}</a></div>
                            <div class="top-barra" role="img" aria-label=format!("{n} actividades")><span style=format!("width:{ancho}%")></span></div>
                            <small>"Actividades totales: "<b>{*n}</b></small>
                        </div>
                    </li>
                }
            })
            .collect_view();
        view! { <ol class="top-lista">{items}</ol> }.into_any()
    };

    let sin_try = d.try_bu.is_none();
    view! {
        {hero}
        <div class="inicio-grid" class:sin-try=sin_try>
            <section class="tarjeta inicio-bloque inicio-anuncios">
                <div class="inicio-cab"><h3>"Anuncios"</h3><a class="link-suave" href="#/anuncios">"Ver todos →"</a></div>
                {html_anuncios}
            </section>
            {html_try}
            <section class="tarjeta inicio-bloque inicio-agenda">
                <div class="inicio-cab"><h3>"Próximas actividades"</h3><a class="link-suave" href="#/calendario">"Calendario →"</a></div>
                {html_agenda}
            </section>
            <section class="tarjeta inicio-bloque inicio-reciente">
                <div class="inicio-cab"><h3>"Actividad reciente"</h3><a class="link-suave" href="#/actividad">"Registrar actividad →"</a></div>
                {html_recientes}
            </section>
            <section class="tarjeta inicio-bloque inicio-top">
                <div class="inicio-cab"><div>
                    <h3>{format!("Más activos de {mes_min}")}</h3>
                    <p class="inicio-sub">"Top 3 en actividades que cuentan para el total"</p>
                </div></div>
                {html_top}
            </section>
        </div>
    }
    .into_any()
}

// ------------------------------------------------------------------ ANUNCIOS (lectura)

#[component]
pub fn Anuncios() -> impl IntoView {
    let datos = RwSignal::new(None::<Result<(Vec<Anuncio>, Firmas), Error>>);
    let cargar = move || {
        spawn_local(async move {
            let (l, f) = futures::join!(crate::api::listar_anuncios(100), firmas());
            datos.try_set(Some(l.map(|l| (l, f))));
        })
    };
    cargar();
    // Si la Comandancia publica o edita un anuncio mientras está abierta, se actualiza sola.
    realtime::suscribir_vista(&["anuncios"], cargar);

    view! {
        <div class="herramientas"><a class="btn chico" href="#/inicio">"← Inicio"</a></div>
        {move || match datos.get() {
            None => view! { <Vacio texto="Cargando…"/> }.into_any(),
            Some(Err(e)) => {
                crate::ui::fallo(&e);
                view! { <Vacio texto="No se pudieron cargar los anuncios."/> }.into_any()
            }
            Some(Ok((l, (miembros, ids)))) => {
                if l.is_empty() {
                    return view! { <div class="anuncios-grilla"><div class="vacio">"No hay anuncios."</div></div> }.into_any();
                }
                let tarjetas = l
                    .into_iter()
                    .map(|x| {
                        let (x2, m2, i2) = (x.clone(), miembros.clone(), ids.clone());
                        view! {
                            <a class="tarjeta anuncio-tarjeta" href="#/anuncios" data-anuncio=x.id on:click=move |e: ev::MouseEvent| {
                                e.prevent_default();
                                abrir_anuncio(x2.clone(), m2.clone(), i2.clone());
                            }>
                                <Banner anuncio=x.clone()/>
                                <div class="anuncio-tarjeta-pie">
                                    <Firma anuncio=x.clone() miembros=miembros.clone() ids_bu=ids.clone() chica=true/>
                                    <span>{fecha_anuncio(&x)}</span>
                                </div>
                            </a>
                        }
                    })
                    .collect_view();
                view! { <div class="anuncios-grilla">{tarjetas}</div> }.into_any()
            }
        }}
    }
}
