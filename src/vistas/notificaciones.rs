//! Notificaciones (campanita de la barra superior).
//!
//! Avisa de los anuncios nuevos y de las actividades que otra cuenta cargó con vos como realizador. "Nuevo" es lo
//! publicado después de la última vez que la cuenta abrió la campanita (se guarda en la base: vale en cualquier compu).
//!
//! Mejoras respecto del original (spec B §14):
//! - Las fechas se comparan como instantes (no como texto) y en hora del servidor.
//! - Realtime: un cambio en `actividades` solo recarga si te incluye (el original recargaba en TODOS los clientes
//!   ante cualquier actividad de cualquiera), con ráfagas agrupadas.
//! - El estado vive dentro del componente: al cerrar sesión no queda nada de la cuenta anterior.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use serde_json::json;
use wasm_bindgen::JsCast;

#[allow(unused_imports)]
use crate::estado::Ruta;
use crate::config::{self, AVISO_HABILITADAS, SECCIONES_HABILITADAS};
use crate::estado::app;
use crate::modelos::Anuncio;
use crate::sb::realtime;
use crate::sb::rest::{de, rpc};
use crate::util;

#[derive(Clone, Debug, PartialEq)]
struct Notif {
    id: String,
    actividad: bool,
    /// Instante (ms) para ordenar y saber si es nueva.
    ms: f64,
    fecha: String,
    titulo: String,
    texto: String,
    anuncio: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct ActConmigo {
    id: i64,
    tipo: String,
    fecha: String,
    hora: String,
    autor_miembro: Option<i64>,
    creado_en: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Autor {
    id: i64,
    grado: Option<String>,
    nombre: String,
}

fn nombre_act_notif(t: &str) -> &'static str {
    match t {
        "ent_21" => "Entrenamiento 21st",
        "ent_esp" => "Capacitación élite",
        "ent_bu" => "Entrenamiento BU",
        "rol_pj" => "Rol de PJ",
        "minirol" => "Minirol",
        "try_bu" => "Try BU",
        "try_21" => "Try 21st",
        "try_esp" => "Try de especialización",
        _ => "una actividad",
    }
}

fn ms_de(ts: &str) -> f64 {
    util::parse_ts(ts).map(|t| t.timestamp_millis() as f64).unwrap_or(0.0)
}

fn hay_aviso_fijo() -> bool {
    !SECCIONES_HABILITADAS.is_empty() && !AVISO_HABILITADAS.is_empty()
}
fn clave_aviso_fijo() -> String {
    format!("bd21_aviso_fijo_{}", app().mi_perfil_id())
}
fn aviso_fijo_nuevo() -> bool {
    hay_aviso_fijo() && util::storage_get(&clave_aviso_fijo()).as_deref() != Some(AVISO_HABILITADAS)
}

/// Actividades vigentes donde figura el miembro y que cargó otra cuenta (las últimas 15), con su autor.
async fn actividades_cargadas_conmigo(miembro: i64, perfil: &str) -> Result<Vec<(ActConmigo, Option<Autor>)>, crate::sb::Error> {
    let acts: Vec<ActConmigo> = de("actividades")
        .select("id,tipo,fecha,hora,autor_perfil,autor_miembro,creado_en")
        .contiene("participantes", &[miembro])
        .neq("autor_perfil", perfil)
        .eq("anulada", false)
        .order("creado_en", false)
        .limit(15)
        .get()
        .await?;
    let mut ids: Vec<i64> = acts.iter().filter_map(|a| a.autor_miembro).collect();
    ids.sort_unstable();
    ids.dedup();
    let autores: Vec<Autor> = if ids.is_empty() { vec![] } else { de("miembros").select("id,grado,nombre").en("id", &ids).get().await.unwrap_or_default() };
    let por_id: HashMap<i64, Autor> = autores.into_iter().map(|a| (a.id, a)).collect();
    Ok(acts
        .into_iter()
        .map(|a| {
            let autor = a.autor_miembro.and_then(|id| por_id.get(&id).cloned());
            (a, autor)
        })
        .collect())
}

async fn cargar() -> Option<(Vec<Notif>, HashMap<i64, Anuncio>)> {
    let a = app();
    let yo = a.mi_perfil_id();
    if yo.is_empty() {
        return None;
    }
    let mi_id = a.mi_miembro_id();
    let (anuncios, acts) = futures::join!(crate::api::listar_anuncios(20), async {
        match mi_id {
            Some(id) => actividades_cargadas_conmigo(id, &yo).await.unwrap_or_default(),
            None => vec![],
        }
    });
    let anuncios = anuncios.ok()?;
    let mut lista: Vec<Notif> = anuncios
        .iter()
        .filter(|x| x.autor_perfil.as_deref() != Some(yo.as_str())) // los propios no se notifican
        .map(|x| Notif {
            id: format!("anuncio-{}", x.id),
            actividad: false,
            ms: ms_de(&x.creado_en),
            fecha: x.creado_en.clone(),
            titulo: x.titulo.clone(),
            texto: x.bajada.clone(),
            anuncio: Some(x.id),
        })
        .collect();
    for (x, autor) in acts {
        let quien = autor.map(|m| format!("{} {}", m.grado.unwrap_or_default(), m.nombre).trim().to_string()).unwrap_or_else(|| "Alguien".into());
        let mut partes = x.fecha.split('-');
        let (_, m, d) = (partes.next(), partes.next().unwrap_or(""), partes.next().unwrap_or(""));
        let hora = if x.hora.is_empty() { String::new() } else { format!(" a las {}", x.hora.chars().take(5).collect::<String>()) };
        lista.push(Notif {
            id: format!("act-{}", x.id),
            actividad: true,
            ms: ms_de(&x.creado_en),
            fecha: x.creado_en.clone(),
            titulo: format!("{quien} te colocó como realizador"),
            texto: format!("Cargó {} del {d}/{m}{hora}. Ya te cuenta a vos también: no la cargues de nuevo.", nombre_act_notif(&x.tipo)),
            anuncio: None,
        });
    }
    lista.sort_by(|x, y| y.ms.partial_cmp(&x.ms).unwrap_or(std::cmp::Ordering::Equal));
    Some((lista, anuncios.into_iter().map(|x| (x.id, x)).collect()))
}

/// ¿El cambio de realtime le importa a esta cuenta? `ya_esta` = la actividad ya figura en la lista (p. ej. la anularon
/// o me sacaron de los participantes).
fn me_importa(c: &realtime::Cambio, ya_esta: impl Fn(i64) -> bool) -> bool {
    if c.tabla != "actividades" || c.tipo == "DELETE" {
        return true;
    }
    if c.nuevo.get("id").and_then(|v| v.as_i64()).map(ya_esta).unwrap_or(false) {
        return true;
    }
    let Some(yo) = app().mi_miembro_id() else { return false };
    match c.nuevo.get("participantes") {
        Some(serde_json::Value::Array(v)) => v.iter().any(|x| x.as_i64() == Some(yo)),
        Some(serde_json::Value::String(s)) => s.trim_matches(|c| c == '{' || c == '}').split(',').any(|x| x.trim() == yo.to_string()),
        _ => true,
    }
}

fn icono_pin() -> &'static str {
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 17v5"/><path d="M9 10.8V5h6v5.8l2.5 3.2h-11z"/><path d="M8 5h8"/></svg>"#
}

#[component]
pub fn Campana() -> impl IntoView {
    let a = app();
    let lista = RwSignal::new(Vec::<Notif>::new());
    let anuncios = StoredValue::new(HashMap::<i64, Anuncio>::new());
    let vistas_ms = RwSignal::new(a.perfil.with_untracked(|p| p.as_ref().and_then(|p| p.notif_vistas_en.clone())).map(|t| ms_de(&t)).filter(|m| *m > 0.0).unwrap_or_else(util::ahora_ms));
    let abierta = RwSignal::new(false);
    let nuevas_al_abrir = RwSignal::new(HashSet::<String>::new());
    // Se re-pinta el contador cuando cambia el aviso fijo (vive en localStorage, no es reactivo).
    let fijo_visto = RwSignal::new(0u32);

    let recargar = move || {
        spawn_local(async move {
            if let Some((l, an)) = cargar().await {
                if anuncios.try_set_value(an).is_none() {
                    lista.try_set(l);
                }
            }
        })
    };
    recargar();

    // Realtime: anuncios y actividades que me incluyen, con ráfagas agrupadas (400 ms). Se cancela al desmontar.
    let pendiente = Rc::new(Cell::new(false));
    let sub = realtime::suscribir(&["anuncios", "actividades"], move |c| {
        if !me_importa(c, |id| lista.with_untracked(|l| l.iter().any(|n| n.id == format!("act-{id}")))) || pendiente.replace(true) {
            return;
        }
        let pendiente = pendiente.clone();
        spawn_local(async move {
            gloo_timers::future::TimeoutFuture::new(400).await;
            pendiente.set(false);
            recargar();
        });
    });
    on_cleanup(move || realtime::cancelar(sub));

    // Links a perfiles sin permiso: ni se entra, solo sale el aviso (vive mientras exista la barra).
    crate::vistas::perfil::instalar_interceptor_perfiles();

    let nuevas = move || {
        let v = vistas_ms.get();
        lista.with(|l| l.iter().filter(|n| n.ms > v).count()) + {
            fijo_visto.track();
            usize::from(aviso_fijo_nuevo())
        }
    };

    let n_nuevas = Memo::new(move |_| nuevas());
    let hay_nuevas = Memo::new(move |_| n_nuevas.get() > 0);
    let cerrar = move || abierta.set(false);
    let abrir = move || {
        abierta.set(true);
        let v = vistas_ms.get_untracked();
        let nuevas: HashSet<String> = lista.with_untracked(|l| l.iter().filter(|n| n.ms > v).map(|n| n.id.clone()).collect());
        let hubo = !nuevas.is_empty();
        nuevas_al_abrir.set(nuevas);
        if aviso_fijo_nuevo() {
            util::storage_set(&clave_aviso_fijo(), AVISO_HABILITADAS);
            fijo_visto.update(|x| *x += 1);
        }
        if hubo {
            spawn_local(async move {
                let ts = rpc::<Option<String>>("marcar_notificaciones_vistas", json!({})).await.ok().flatten();
                let ms = ts.as_deref().map(ms_de).filter(|m| *m > 0.0).unwrap_or_else(util::ahora_ms);
                vistas_ms.try_set(ms);
                // Sin notificar: es un dato interno y no tiene que redibujar la app.
                if let Some(ts) = ts {
                    app().perfil.update_untracked(|p| {
                        if let Some(p) = p {
                            p.notif_vistas_en = Some(ts);
                        }
                    });
                }
            });
        }
    };

    // Clic afuera o Escape: se cierra.
    let h1 = window_event_listener(ev::click, move |e| {
        if !abierta.get_untracked() {
            return;
        }
        let dentro = e
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .and_then(|el| el.closest(".notif").ok().flatten())
            .is_some();
        if !dentro {
            abierta.set(false);
        }
    });
    let h2 = window_event_listener(ev::keydown, move |e| {
        if e.key() == "Escape" && abierta.get_untracked() {
            abierta.set(false);
        }
    });
    on_cleanup(move || {
        h1.remove();
        h2.remove();
    });

    let etiqueta = move || {
        let n = nuevas();
        if n == 0 {
            "Notificaciones".to_string()
        } else {
            format!("Notificaciones: {n} nueva{}", if n == 1 { "" } else { "s" })
        }
    };

    let panel = move || {
        let nuevas = nuevas_al_abrir.get();
        let items = lista.get();
        let fijo = hay_aviso_fijo().then(|| {
            view! {
                <div class="notif-item notif-fija">
                    <span class="notif-ico" aria-hidden="true" inner_html=icono_pin()></span>
                    <span class="notif-txt"><small>"Aviso fijo"</small><strong class="notif-fija-txt">{AVISO_HABILITADAS}</strong></span>
                </div>
            }
        });
        let vacio = items.is_empty();
        let items = items
            .into_iter()
            .map(|n| {
                let es_nueva = nuevas.contains(&n.id);
                let icono = config::svg_icono(if n.actividad { "actividad" } else { "anuncios_cmd" }, "");
                let (actividad, anuncio) = (n.actividad, n.anuncio);
                let click = move |_| {
                    cerrar();
                    if actividad {
                        util::ir_a("#/perfil");
                    } else if let Some(x) = anuncio.and_then(|id| anuncios.with_value(|m| m.get(&id).cloned())) {
                        crate::vistas::inicio::abrir_anuncio_cargando(x);
                    } else {
                        util::ir_a("#/anuncios");
                    }
                };
                let titulo = if n.titulo.is_empty() { "Anuncio".to_string() } else { n.titulo.clone() };
                view! {
                    <button type="button" class="notif-item" class:nueva=es_nueva on:click=click>
                        <span class="notif-ico" aria-hidden="true" inner_html=icono></span>
                        <span class="notif-txt">
                            <small>{if actividad { "Actividad cargada con vos" } else { "Nuevo anuncio" }}{es_nueva.then(|| view! { " "<b>"· Nuevo"</b> })}</small>
                            <strong>{titulo}</strong>
                            {(!n.texto.is_empty()).then(|| view! { <span>{n.texto.clone()}</span> })}
                            <time>{util::hace_cuanto(&n.fecha)}</time>
                        </span>
                    </button>
                }
            })
            .collect_view();
        view! {
            <div class="notif-cab"><strong>"Notificaciones"</strong></div>
            <div class="notif-lista">
                {fijo}
                {items}
                {vacio.then(|| view! { <p class="vacio-chico">"No tenés notificaciones."</p> })}
            </div>
            <a class="notif-pie" href="#/anuncios" on:click=move |_| cerrar()>"Ver todos los anuncios"</a>
        }
    };

    view! {
        <div class="notif" id="notif">
            <button class="btn-notif" id="btn-notif" type="button" title="Notificaciones"
                class:con-nuevas=hay_nuevas
                aria-label=etiqueta
                aria-expanded=move || abierta.get().to_string()
                on:click=move |_| if abierta.get_untracked() { cerrar() } else { abrir() }>
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9"/><path d="M10.3 21a1.94 1.94 0 0 0 3.4 0"/></svg>
                <span class="notif-n" id="notif-n" hidden=move || nuevas() == 0>{move || { let n = nuevas(); if n > 9 { "9+".to_string() } else { n.to_string() } }}</span>
            </button>
            <div class="notif-panel" id="notif-panel" hidden=move || !abierta.get()>
                {move || abierta.get().then(panel)}
            </div>
        </div>
    }
}
