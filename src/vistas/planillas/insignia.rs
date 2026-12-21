//! Marca de inactividad en las planillas (spec C §6.4): insignia, menú flotante y modal con el aviso.

use std::cell::RefCell;
use std::collections::HashMap;

use chrono::Datelike;
use leptos::ev;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

use super::{tras_dibujar, Ctx};
use crate::modelos::Inactividad;
use crate::ui::{abrir_modal, cerrar_modal};
use crate::util;

/// Fecha como la muestra `toLocaleDateString('es-AR')`: `d/m/aaaa`.
pub(crate) fn fecha_es(iso: &str) -> String {
    util::parse_fecha(iso).map(|d| format!("{}/{}/{}", d.day(), d.month(), d.year())).unwrap_or_default()
}

/// Timestamp como `toLocaleString('es-AR', { dateStyle: 'short', timeStyle: 'short' })`: `dd/mm/aa, hh:mm`.
pub(crate) fn fecha_hora_es(ts: &str) -> String {
    util::ts_es(ts).map(|d| d.format("%d/%m/%y, %H:%M").to_string()).unwrap_or_default()
}

pub(crate) fn nombre_tipo(t: &str) -> String {
    match t {
        "total" => "Inactividad".into(),
        "parcial" => "Reducción de actividad".into(),
        x => x.to_string(),
    }
}

/// Estado del aviso según la fecha de España (la del servidor).
pub(crate) fn estado(x: &Inactividad) -> (&'static str, &'static str) {
    let hoy = util::iso(util::hoy());
    if x.anulada {
        ("Anulada", "")
    } else if x.cancelada {
        ("Cancelada", "")
    } else if hoy.as_str() < x.desde.as_str() {
        ("Programada", "programada")
    } else if hoy.as_str() > x.hasta.as_str() {
        ("Finalizada", "")
    } else {
        ("En curso", "en-curso")
    }
}

fn dias_entre(a: &str, b: &str) -> i64 {
    match (util::parse_fecha(a), util::parse_fecha(b)) {
        (Some(a), Some(b)) => (b - a).num_days() + 1,
        _ => 0,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MenuInact {
    pub avisos: Vec<Inactividad>,
    pub nombre: String,
    pub izq: f64,
    pub arriba: f64,
    pub abajo: f64,
}

/// ` ☾ Inactivo` / ` ☾ Reducción` (vacío si no hay avisos).
pub(crate) fn insignia(ctx: Ctx, avisos: Vec<Inactividad>, nombre: String) -> AnyView {
    if avisos.is_empty() {
        return ().into_any();
    }
    let total = avisos.iter().any(|x| x.tipo == "total");
    let rangos = avisos.iter().map(|x| format!("{} al {}", fecha_es(&x.desde), fecha_es(&x.hasta))).collect::<Vec<_>>().join(" y ");
    let title = format!(
        "Declaró {} del {rangos}. Clic para ver el aviso.",
        if total { "inactividad" } else { "reducción de actividad" }
    );
    let ids = avisos.iter().map(|x| x.id.to_string()).collect::<Vec<_>>().join(",");
    let nombre2 = nombre.clone();
    view! {
        " "
        <button type="button" class={if total { "insignia-inact total" } else { "insignia-inact " }} data-ver-inact=ids data-nombre=nombre2 title=title
            on:click=move |e: ev::MouseEvent| {
                e.prevent_default();
                e.stop_propagation();
                let Some(b) = e.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) else { return };
                let r = b.get_bounding_client_rect();
                ctx.menu.set(Some(MenuInact { avisos: avisos.clone(), nombre: nombre.clone(), izq: r.left(), arriba: r.top(), abajo: r.bottom() }));
            }>
            {if total { "☾ Inactivo" } else { "☾ Reducción" }}
        </button>
    }
    .into_any()
}

thread_local! {
    static OYENTES: RefCell<HashMap<u64, (String, js_sys::Function, Closure<dyn FnMut(web_sys::Event)>)>> = RefCell::new(HashMap::new());
    static SIGUIENTE: RefCell<u64> = const { RefCell::new(1) };
}

/// Escucha un evento del documento en fase de captura (p. ej. `scroll` de cualquier contenedor) mientras viva la vista.
pub(crate) fn escuchar_captura(evento: &str, f: impl FnMut(web_sys::Event) + 'static) {
    let cb = Closure::<dyn FnMut(web_sys::Event)>::new(f);
    let func: js_sys::Function = cb.as_ref().unchecked_ref::<js_sys::Function>().clone();
    let Some(doc) = util::window().document() else { return };
    let _ = doc.add_event_listener_with_callback_and_bool(evento, &func, true);
    let id = SIGUIENTE.with(|s| {
        let mut s = s.borrow_mut();
        *s += 1;
        *s
    });
    OYENTES.with(|o| o.borrow_mut().insert(id, (evento.to_string(), func, cb)));
    on_cleanup(move || {
        if let Some((ev, f, _cb)) = OYENTES.with(|o| o.borrow_mut().remove(&id)) {
            if let Some(doc) = util::window().document() {
                let _ = doc.remove_event_listener_with_callback_and_bool(&ev, &f, true);
            }
        }
    });
}

/// Menú flotante por aviso: "Ver informe en la base de datos" y "Ver aviso en Discord".
/// Se cierra con clic afuera, Escape, scroll o al salir de la vista.
#[component]
pub(crate) fn MenuFlotante(ctx: Ctx, menu: MenuInact) -> impl IntoView {
    let cerrar = move || ctx.menu.set(None);
    let h1 = window_event_listener(ev::click, move |e| {
        let dentro = e
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .and_then(|el| el.closest(".menu-inact").ok().flatten())
            .is_some();
        if !dentro {
            ctx.menu.try_set(None);
        }
    });
    let h2 = window_event_listener(ev::keydown, move |e| {
        if e.key() == "Escape" {
            ctx.menu.try_set(None);
        }
    });
    on_cleanup(move || {
        h1.remove();
        h2.remove();
    });
    escuchar_captura("scroll", move |_| {
        ctx.menu.try_set(None);
    });
    // Posición: debajo del botón (o arriba si no entra), sin salirse de la ventana.
    let (izq, arriba, abajo) = (menu.izq, menu.arriba, menu.abajo);
    leptos::task::spawn_local(async move {
        tras_dibujar().await;
        let w = util::window();
        let Some(el) = w
            .document()
            .and_then(|d| d.query_selector(".menu-inact").ok().flatten())
            .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
        else {
            return;
        };
        let ancho = w.inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(1000.0);
        let alto = w.inner_height().ok().and_then(|v| v.as_f64()).unwrap_or(800.0);
        let (mw, mh) = (el.offset_width() as f64, el.offset_height() as f64);
        let x = izq.min(ancho - mw - 8.0).max(8.0);
        let y = if abajo + mh + 8.0 > alto { (arriba - mh - 4.0).max(8.0) } else { abajo + 4.0 };
        let _ = el.style().set_property("left", &format!("{x}px"));
        let _ = el.style().set_property("top", &format!("{y}px"));
        if let Some(b) = el.query_selector("button").ok().flatten().and_then(|b| b.dyn_into::<web_sys::HtmlElement>().ok()) {
            let _ = b.focus();
        }
    });
    let nombre = menu.nombre.clone();
    view! {
        <div class="menu-inact" role="menu" style=format!("left:{izq}px;top:{}px", abajo + 4.0)>
            {menu.avisos.into_iter().map(|x| {
                let link = x.link.clone();
                let seguro = util::url_segura(&link);
                let cab = format!("{} · {} al {}", nombre_tipo(&x.tipo), fecha_es(&x.desde), fecha_es(&x.hasta));
                let nombre = nombre.clone();
                view! {
                    <div class="menu-inact-cab">{cab}</div>
                    <button type="button" role="menuitem" on:click=move |_| { cerrar(); ver_inactividad(vec![x.clone()], nombre.clone()); }>
                        <span>"▤"</span>" Ver informe en la base de datos"
                    </button>
                    {seguro.then(|| view! {
                        <a role="menuitem" href=link target="_blank" rel="noopener noreferrer" on:click=move |_| cerrar()>
                            <span>"↗"</span>" Ver aviso en Discord"
                        </a>
                    })}
                }
            }).collect_view()}
        </div>
    }
}

/// Modal `Inactividad · {nombre}` con los datos de cada aviso.
pub(crate) fn ver_inactividad(avisos: Vec<Inactividad>, nombre: String) {
    abrir_modal(format!("Inactividad · {nombre}"), "", move || {
        view! {
            {avisos.iter().map(|x| {
                let (txt, clase) = estado(x);
                let link = x.link.clone();
                view! {
                    <div class="detalle-inact">
                        <div class="detalle-inact-cab">
                            <strong>{nombre_tipo(&x.tipo)}</strong>
                            <span class=format!("etiqueta estado-inact {clase}")>{txt}</span>
                        </div>
                        <div class="detalle-inact-datos">
                            <div><span class="dato-etiqueta">"Desde"</span><div>{fecha_es(&x.desde)}</div></div>
                            <div><span class="dato-etiqueta">"Hasta"</span><div>{fecha_es(&x.hasta)}</div></div>
                            <div><span class="dato-etiqueta">"Duración"</span><div>{format!("{} días", dias_entre(&x.desde, &x.hasta))}</div></div>
                            <div><span class="dato-etiqueta">"Informada el"</span><div>{fecha_hora_es(&x.creado_en)}</div></div>
                        </div>
                        <span class="dato-etiqueta">"Motivo"</span>
                        <p class="detalle-inact-motivo">{x.motivo.clone()}</p>
                        {util::url_segura(&link).then(|| view! {
                            <a class="btn chico" href=link target="_blank" rel="noopener noreferrer">"Ver aviso en Discord ↗"</a>
                        })}
                    </div>
                }
            }).collect_view()}
            <div class="modal-pie">
                <a class="btn" href="#/inactividad" on:click=move |_| cerrar_modal()>"Ir a Informar inactividad"</a>
                <button type="button" class="btn primario" on:click=move |_| cerrar_modal()>"Cerrar"</button>
            </div>
        }
        .into_any()
    });
}
