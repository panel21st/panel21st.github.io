//! Modo orden (Administrador Web): arrastrar nombres para cambiar el orden DENTRO del mismo rango.
//! El orden se guarda en `miembros.orden` (RPC `ordenar_miembros`) y lo usan todas las listas (vía `comparar_rango`).
//!
//! # Cómo usarlo desde una vista (Miembros, Escalafón, planillas…)
//!
//! ```ignore
//! use crate::vistas::orden;
//! orden::usar_orden();                       // una vez, dentro del componente de la vista
//! view! {
//!     <tr data-mid=m.id data-rango=orden::rango_attr(m.grado()) draggable=orden::draggable()> … </tr>
//! }
//! ```
//!
//! - Los elementos ordenables llevan `data-mid` (id del miembro) y `data-rango` (`rango_attr(grado)`), y tienen que ser
//!   HERMANOS en el DOM (mismo padre): solo se puede soltar sobre otro del mismo padre y del mismo `data-rango`.
//! - Filas `<tr>` (o elementos muy anchos) se reordenan según la mitad vertical; tarjetas en grilla, según la horizontal.
//! - Al soltar, si cambió el orden: guarda, avisa `Orden guardado.` y vuelve a dibujar la vista (`app().recargar()`).
//! - Solo está activo con `app().ordenando`, siendo Administrador Web y en una sección de `config::SECCIONES_ORDENABLES`
//!   (`activo()`); el botón "Ordenar" de la barra superior y la clase `body.ordenando` los maneja el shell.
//! - Las tropas no tienen `orden` (la RPC solo toca `miembros`): no les pongas `data-mid`.
//!
//! Mejora respecto del original: no hay `MutationObserver` sobre todo `#contenido` (se disparaba con cada cambio del DOM
//! de cualquier página); los oyentes de arrastre se instalan una sola vez y el atributo `draggable` lo pone la vista
//! (o, como respaldo, se pone al apretar el mouse sobre el elemento).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use leptos::prelude::*;
use serde_json::json;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

use crate::config::SECCIONES_ORDENABLES;
use crate::estado::app;
use crate::modelos::{comparar_rango, Miembro};
use crate::sb::Error;
use crate::ui::{aviso, fallo};
use crate::util::norm_rango;

/// ¿Está activo el modo orden en la sección actual? (reactivo)
pub fn activo() -> bool {
    let a = app();
    let id = a.ruta.with(|r| r.id.clone());
    a.ordenando.get() && a.es_admin() && SECCIONES_ORDENABLES.contains(&id.as_str())
}

fn activo_ahora() -> bool {
    let a = app();
    let id = a.ruta.with_untracked(|r| r.id.clone());
    let admin = a.perfil.with_untracked(|p| p.as_ref().map(|p| p.rango).unwrap_or(0)) >= crate::config::RANGO_ADMIN;
    a.ordenando.get_untracked() && admin && SECCIONES_ORDENABLES.contains(&id.as_str())
}

/// Valor del atributo `data-rango` para un grado (rango normalizado).
pub fn rango_attr(grado: &str) -> String {
    norm_rango(grado)
}

/// Para el atributo `draggable` de los elementos ordenables: `Some("true")` con el modo activo.
pub fn draggable() -> impl Fn() -> Option<&'static str> + Send + Sync + Clone + 'static {
    move || activo().then_some("true")
}

struct Arrastre {
    el: web_sys::HtmlElement,
    antes: String,
}

thread_local! {
    static INSTALADO: Cell<bool> = const { Cell::new(false) };
    static ARRASTRE: RefCell<Option<Arrastre>> = const { RefCell::new(None) };
    static GUARDANDO: Cell<bool> = const { Cell::new(false) };
}

/// ¿Se está guardando un orden? (para no repintar una lista a mitad de camino)
pub fn guardando() -> bool {
    GUARDANDO.with(|g| g.get())
}

/// Instala (una sola vez en toda la app) los oyentes de arrastre. Llamalo dentro del componente de cada vista ordenable.
pub fn usar_orden() {
    if INSTALADO.with(|i| i.replace(true)) {
        return;
    }
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else { return };
    let escuchar = |tipo: &str, f: Box<dyn FnMut(web_sys::Event)>| {
        let c = Closure::wrap(f);
        let _ = doc.add_event_listener_with_callback(tipo, c.as_ref().unchecked_ref());
        c.forget();
    };
    // Respaldo: si la vista no puso `draggable`, se pone al apretar el mouse (antes de que empiece el arrastre).
    escuchar(
        "mousedown",
        Box::new(|e| {
            if !activo_ahora() {
                return;
            }
            if let Some(el) = elemento_orden(&e) {
                let _ = el.set_attribute("draggable", "true");
            }
        }),
    );
    escuchar(
        "dragstart",
        Box::new(|e| {
            if !activo_ahora() {
                return;
            }
            let Some(el) = elemento_orden(&e) else { return };
            let antes = ids_hermanos(&el).iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
            let _ = el.class_list().add_1("arrastrando");
            if let Some(dt) = e.dyn_ref::<web_sys::DragEvent>().and_then(|d| d.data_transfer()) {
                dt.set_effect_allowed("move");
                let _ = dt.set_data("text/plain", &el.get_attribute("data-mid").unwrap_or_default());
                dt.set_drag_image(&el, 20, 20);
            }
            ARRASTRE.with(|a| *a.borrow_mut() = Some(Arrastre { el, antes }));
        }),
    );
    escuchar(
        "dragover",
        Box::new(|e| {
            let Some(el) = ARRASTRE.with(|a| a.borrow().as_ref().map(|x| x.el.clone())) else { return };
            let Some(ev) = e.dyn_ref::<web_sys::DragEvent>() else { return };
            let dest = e
                .target()
                .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                .and_then(|t| t.closest("[data-mid]").ok().flatten())
                .and_then(|d| d.dyn_into::<web_sys::HtmlElement>().ok());
            let Some(dest) = dest else { return };
            let mismo = dest.is_same_node(Some(&el));
            let valido = !mismo
                && dest.parent_element().map(|p| Some(p) == el.parent_element()).unwrap_or(false)
                && dest.get_attribute("data-rango") == el.get_attribute("data-rango");
            if !valido {
                if !mismo {
                    if let Some(dt) = ev.data_transfer() {
                        dt.set_drop_effect("none");
                    }
                }
                return;
            }
            e.prevent_default();
            if let Some(dt) = ev.data_transfer() {
                dt.set_drop_effect("move");
            }
            let r = dest.get_bounding_client_rect();
            // Tarjetas en grilla: según X; filas (o elementos muy anchos): según Y.
            let horizontal = dest.tag_name() != "TR" && r.width() < r.height() * 3.5;
            let despues = if horizontal {
                ev.client_x() as f64 > r.left() + r.width() / 2.0
            } else {
                ev.client_y() as f64 > r.top() + r.height() / 2.0
            };
            let Some(padre) = dest.parent_node() else { return };
            let el_nodo: &web_sys::Node = el.as_ref();
            if despues {
                let sig = dest.next_element_sibling();
                if sig.as_ref().map(|s| !s.is_same_node(Some(el_nodo))).unwrap_or(true) {
                    let _ = padre.insert_before(el_nodo, sig.as_ref().map(|s| s.as_ref()));
                }
            } else {
                let ant = dest.previous_element_sibling();
                if ant.as_ref().map(|s| !s.is_same_node(Some(el_nodo))).unwrap_or(true) {
                    let _ = padre.insert_before(el_nodo, Some(dest.as_ref()));
                }
            }
        }),
    );
    escuchar(
        "drop",
        Box::new(|e| {
            if ARRASTRE.with(|a| a.borrow().is_some()) {
                e.prevent_default();
            }
        }),
    );
    escuchar(
        "dragend",
        Box::new(|_| {
            let Some(Arrastre { el, antes }) = ARRASTRE.with(|a| a.borrow_mut().take()) else { return };
            let _ = el.class_list().remove_1("arrastrando");
            let ids = ids_hermanos(&el);
            let ahora = ids.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
            if ahora == antes {
                return;
            }
            GUARDANDO.with(|g| g.set(true));
            leptos::task::spawn_local(async move {
                match guardar_orden(&ids).await {
                    Ok(()) => aviso("Orden guardado."),
                    Err(e) => fallo(&e),
                }
                GUARDANDO.with(|g| g.set(false));
                app().recargar();
            });
        }),
    );
}

/// El elemento ordenable (`[data-mid]` dentro de `#contenido`) donde ocurrió el evento.
fn elemento_orden(e: &web_sys::Event) -> Option<web_sys::HtmlElement> {
    e.target()
        .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        .and_then(|t| t.closest("#contenido [data-mid]").ok().flatten())
        .and_then(|d| d.dyn_into::<web_sys::HtmlElement>().ok())
}

/// Ids de los del mismo rango dentro del mismo contenedor, en el orden en que se ven.
fn ids_hermanos(el: &web_sys::HtmlElement) -> Vec<i64> {
    let rango = el.get_attribute("data-rango");
    let Some(padre) = el.parent_element() else { return vec![] };
    let hijos = padre.children();
    (0..hijos.length())
        .filter_map(|i| hijos.item(i))
        .filter(|x| x.get_attribute("data-rango") == rango)
        .filter_map(|x| x.get_attribute("data-mid").and_then(|v| v.parse().ok()))
        .collect()
}

/// Reparte los lugares que ya ocupan esos miembros (dentro de su rango) en el nuevo orden: todo el rango queda
/// numerado de 10 en 10 y se mandan solo los que cambiaron. `ids`: miembros en el orden nuevo.
pub async fn guardar_orden(ids: &[i64]) -> Result<(), Error> {
    let todos = crate::api::listar_miembros().await?;
    let por_id: HashMap<i64, &Miembro> = todos.iter().map(|m| (m.id, m)).collect();
    let elegidos: Vec<&Miembro> = ids.iter().filter_map(|id| por_id.get(id).copied()).collect();
    let mut rangos: Vec<String> = vec![];
    for m in &elegidos {
        let r = norm_rango(m.grado());
        if !rangos.contains(&r) {
            rangos.push(r);
        }
    }
    let mut cambios = vec![];
    for rg in rangos {
        let mut lista: Vec<&Miembro> = todos.iter().filter(|m| norm_rango(m.grado()) == rg).collect();
        lista.sort_by(|a, b| comparar_rango(a, b));
        let nuevos: Vec<&Miembro> = elegidos.iter().copied().filter(|m| norm_rango(m.grado()) == rg).collect();
        let set: HashSet<i64> = nuevos.iter().map(|m| m.id).collect();
        let mut k = 0;
        let final_: Vec<&Miembro> = lista
            .iter()
            .map(|m| {
                if set.contains(&m.id) {
                    k += 1;
                    nuevos[k - 1]
                } else {
                    *m
                }
            })
            .collect();
        for (i, m) in final_.iter().enumerate() {
            let o = (i as i64 + 1) * 10;
            if m.orden != Some(o) {
                cambios.push(json!({ "id": m.id, "orden": o }));
            }
        }
    }
    if !cambios.is_empty() {
        crate::sb::rest::rpc_sin("ordenar_miembros", json!({ "p_orden": cambios })).await?;
    }
    Ok(())
}
