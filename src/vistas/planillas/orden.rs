//! Modo orden (Administrador Web, `body.ordenando`): arrastrar filas dentro del mismo rango (`orden.js`).
//!
//! Mientras se arrastra se mueven los nodos del DOM; al soltar se guarda el orden nuevo y se recarga la sección.

use std::cell::RefCell;

use leptos::task::spawn_local;
use wasm_bindgen::JsCast;
use web_sys::{DragEvent, Element};

use super::datos;
use crate::estado::app;
use crate::ui::{aviso, fallo};
use crate::util;

thread_local! {
    static ARRASTRANDO: RefCell<Option<Element>> = const { RefCell::new(None) };
}

fn activo() -> bool {
    util::window()
        .document()
        .and_then(|d| d.body())
        .map(|b| b.class_list().contains("ordenando"))
        .unwrap_or(false)
}

fn fila_de(ev: &DragEvent) -> Option<Element> {
    ev.target().and_then(|t| t.dyn_into::<Element>().ok()).and_then(|e| e.closest("tr[data-mid][data-rango]").ok().flatten())
}

pub(crate) fn al_arrastrar(ev: DragEvent) {
    if !activo() {
        return;
    }
    let Some(tr) = fila_de(&ev) else { return };
    if let Some(dt) = ev.data_transfer() {
        dt.set_effect_allowed("move");
        let _ = dt.set_data("text/plain", &tr.get_attribute("data-mid").unwrap_or_default());
    }
    let _ = tr.class_list().add_1("arrastrando");
    ARRASTRANDO.with(|a| *a.borrow_mut() = Some(tr));
}

pub(crate) fn al_pasar(ev: DragEvent) {
    let Some(origen) = ARRASTRANDO.with(|a| a.borrow().clone()) else { return };
    let Some(destino) = fila_de(&ev) else { return };
    // Solo dentro del mismo rango y de la misma tabla.
    if destino == origen
        || destino.get_attribute("data-rango") != origen.get_attribute("data-rango")
        || destino.parent_node() != origen.parent_node()
    {
        return;
    }
    ev.prevent_default();
    if let Some(dt) = ev.data_transfer() {
        dt.set_drop_effect("move");
    }
    let r = destino.get_bounding_client_rect();
    let abajo = (ev.client_y() as f64) > r.top() + r.height() / 2.0;
    let Some(padre) = destino.parent_node() else { return };
    let referencia = if abajo { destino.next_sibling() } else { Some(destino.clone().into()) };
    if referencia.as_ref().map(|n| n == origen.as_ref() as &web_sys::Node).unwrap_or(false) {
        return;
    }
    let _ = padre.insert_before(&origen, referencia.as_ref());
}

pub(crate) fn al_soltar(ev: DragEvent) {
    if ARRASTRANDO.with(|a| a.borrow().is_some()) {
        ev.prevent_default();
    }
}

pub(crate) fn al_terminar(_ev: DragEvent) {
    let Some(tr) = ARRASTRANDO.with(|a| a.borrow_mut().take()) else { return };
    let _ = tr.class_list().remove_1("arrastrando");
    let Some(padre) = tr.parent_element() else { return };
    let Ok(lista) = padre.query_selector_all(":scope > tr[data-mid]") else { return };
    let ids: Vec<i64> = (0..lista.length())
        .filter_map(|i| lista.item(i))
        .filter_map(|n| n.dyn_into::<Element>().ok())
        .filter_map(|e| e.get_attribute("data-mid").and_then(|v| v.parse().ok()))
        .collect();
    if ids.is_empty() {
        return;
    }
    spawn_local(async move {
        match datos::guardar_orden(&ids).await {
            Ok(()) => aviso("Orden guardado."),
            Err(e) => fallo(&e),
        }
        app().recargar();
    });
}
