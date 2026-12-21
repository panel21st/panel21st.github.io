//! Ancho automático de columnas (equivalente a `tablas.js`, spec C §9).
//!
//! Cada columna toma el ancho que necesita la mayoría de sus textos (percentil 85), no el del más largo; lo que no
//! entra se corta con "…" y al pasar el mouse se ve completo. Se aplica con `<colgroup>` y la tabla mide la suma.
//! Se recalcula solo cuando la tabla se vuelve a dibujar (no al editar una celda).

use std::cell::RefCell;

use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement};

use crate::util;

const MIN_HOJA: f64 = 52.0;
const MAX_HOJA: f64 = 280.0;
const PERCENTIL: f64 = 0.85;
const MIN_DATOS: f64 = 48.0;
const MAX_DATOS: f64 = 360.0;

thread_local! {
    static LIENZO: RefCell<Option<JsValue>> = const { RefCell::new(None) };
}

/// Ancho de un texto con una fuente (canvas `measureText`, como el original).
fn medir(texto: &str, fuente: &str) -> f64 {
    let ctx = LIENZO.with(|l| {
        if l.borrow().is_none() {
            let c = util::window().document().and_then(|d| d.create_element("canvas").ok()).and_then(|c| {
                let f = js_sys::Reflect::get(&c, &"getContext".into()).ok()?.dyn_into::<js_sys::Function>().ok()?;
                f.call1(&c, &"2d".into()).ok()
            });
            *l.borrow_mut() = c;
        }
        l.borrow().clone()
    });
    let Some(ctx) = ctx else { return texto.chars().count() as f64 * 7.0 };
    let _ = js_sys::Reflect::set(&ctx, &"font".into(), &fuente.into());
    js_sys::Reflect::get(&ctx, &"measureText".into())
        .ok()
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
        .and_then(|f| f.call1(&ctx, &texto.into()).ok())
        .and_then(|m| js_sys::Reflect::get(&m, &"width".into()).ok())
        .and_then(|w| w.as_f64())
        .unwrap_or(0.0)
}

struct Estilo {
    fuente: String,
    pad: f64,
}

fn px(s: &str) -> f64 {
    s.trim().trim_end_matches("px").parse().unwrap_or(0.0)
}

fn estilo(el: &Element) -> Estilo {
    let Ok(Some(e)) = util::window().get_computed_style(el) else {
        return Estilo { fuente: "13px sans-serif".into(), pad: 24.0 };
    };
    let g = |k: &str| e.get_property_value(k).unwrap_or_default();
    Estilo {
        fuente: format!("{} {} {} {}", g("font-style"), g("font-weight"), g("font-size"), g("font-family")),
        pad: px(&g("padding-left")) + px(&g("padding-right")),
    }
}

fn texto(el: &Element) -> String {
    el.text_content().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn elementos(raiz: &Element, sel: &str) -> Vec<Element> {
    let Ok(l) = raiz.query_selector_all(sel) else { return vec![] };
    (0..l.length()).filter_map(|i| l.item(i)).filter_map(|n| n.dyn_into::<Element>().ok()).collect()
}

/// Ancho "típico": el del texto más largo, salvo que supere en más de 40 % al percentil 85.
fn tipico(medidas: &[f64]) -> f64 {
    let n = medidas.len();
    let p = medidas[((n - 1) as f64 * PERCENTIL).floor() as usize].min(medidas[n - 1]);
    let max = medidas[n - 1];
    if max <= p * 1.4 {
        max
    } else {
        p
    }
}

fn aplicar(tabla: &Element, anchos: &[f64]) {
    for cg in elementos(tabla, ":scope > colgroup") {
        cg.remove();
    }
    let Some(doc) = util::window().document() else { return };
    let Ok(cg) = doc.create_element("colgroup") else { return };
    for a in anchos {
        if let Ok(col) = doc.create_element("col") {
            let _ = col.set_attribute("style", &format!("width:{a}px"));
            let _ = cg.append_child(&col);
        }
    }
    let _ = tabla.insert_before(&cg, tabla.first_child().as_ref());
    if let Some(t) = tabla.dyn_ref::<HtmlElement>() {
        let _ = t.style().set_property("width", &format!("{}px", anchos.iter().sum::<f64>()));
    }
    let _ = tabla.class_list().add_1("ajustada");
}

fn filas_de(tabla: &Element, n: usize, con_pie: bool) -> Vec<Vec<Element>> {
    let sel = if con_pie { ":scope > tbody > tr, :scope > tfoot > tr" } else { ":scope > tbody > tr" };
    elementos(tabla, sel).iter().map(|tr| elementos(tr, ":scope > td, :scope > th")).filter(|c| c.len() == n).collect()
}

/// Planillas (`table.hoja`).
fn ajustar_hoja(tabla: &Element) {
    let cab = elementos(tabla, ":scope > thead > tr:first-child > th");
    let n = cab.len();
    if n == 0 {
        return;
    }
    let filas = filas_de(tabla, n, true);
    let compacta = tabla.class_list().contains("compacta");
    let mut anchos = vec![];
    for (c, th) in cab.iter().enumerate() {
        if th.class_list().contains("col-n") {
            anchos.push(44.0);
            continue;
        }
        let e = estilo(th);
        // Encabezado: hasta 2 renglones, sin cortar palabras.
        let titulo = texto(th);
        let palabra = titulo.split_whitespace().map(|p| medir(p, &e.fuente)).fold(0.0, f64::max);
        let min_cab = palabra.max(medir(&titulo, &e.fuente) / 2.0) + e.pad + 2.0;
        let mut medidas = vec![];
        let mut pad = if compacta { 16.0 } else { 24.0 };
        let mut fuente_td: Option<String> = None;
        for fila in &filas {
            let td = &fila[c];
            let t = texto(td);
            if t.is_empty() {
                continue;
            }
            if fuente_td.is_none() {
                let s = estilo(td);
                pad = s.pad;
                fuente_td = Some(s.fuente);
            }
            medidas.push(medir(&t, fuente_td.as_deref().unwrap_or("13px sans-serif")));
        }
        medidas.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let tip = if medidas.is_empty() { 0.0 } else { tipico(&medidas) + pad + 4.0 };
        let es_nombre = th.class_list().contains("col-nombre");
        let minimo = if es_nombre { 140.0 } else { MIN_HOJA };
        // Los nombres entran completos (hasta 210 px).
        let largo = if es_nombre && !medidas.is_empty() { (medidas[medidas.len() - 1] + pad + 4.0).min(210.0) } else { 0.0 };
        anchos.push(minimo.max(min_cab).max(tip).max(largo).min(MAX_HOJA).round());
    }
    aplicar(tabla, &anchos);
    // La columna fija del nombre arranca después de la del número.
    if cab[0].class_list().contains("col-n") {
        for x in elementos(tabla, ".col-nombre") {
            if let Some(h) = x.dyn_ref::<HtmlElement>() {
                let _ = h.style().set_property("left", "44px");
            }
        }
    }
}

/// Tablas de datos (`table.datos`): columnas con controles toman el ancho máximo; `data-sin-cortar` y `data-ancho-min`.
fn ajustar_datos(tabla: &Element) {
    let visible = tabla.dyn_ref::<HtmlElement>().map(|t| t.offset_parent().is_some()).unwrap_or(false);
    if !visible || tabla.query_selector("textarea").ok().flatten().is_some() {
        return;
    }
    let cab = elementos(tabla, ":scope > thead > tr:first-child > th");
    let n = cab.len();
    if n == 0 {
        return;
    }
    let filas = filas_de(tabla, n, false);
    if filas.is_empty() {
        return;
    }
    let mut anchos = vec![];
    for (c, th) in cab.iter().enumerate() {
        let e = estilo(th);
        let titulo = texto(th);
        let palabra = titulo.split_whitespace().map(|p| medir(p, &e.fuente)).fold(0.0, f64::max);
        let min_cab = if titulo.is_empty() { 0.0 } else { palabra.max(medir(&titulo, &e.fuente) / 2.0) } + e.pad + 4.0;
        let mut medidas = vec![];
        let mut interactivo = false;
        let mut est_td: Option<Estilo> = None;
        for fila in &filas {
            let td = &fila[c];
            let hay = |s: &str| td.query_selector(s).ok().flatten();
            if hay("select, input, .btn, button:not(.copiar)").is_some() {
                interactivo = true;
            }
            let t = texto(td);
            if t.is_empty() && hay("select, input, button, img").is_none() {
                continue;
            }
            if est_td.is_none() {
                est_td = Some(estilo(td));
            }
            let s = est_td.as_ref().unwrap();
            // Los desplegables se miden por su opción más larga; los botones suman su relleno.
            let ancho = if let Some(sel) = hay("select") {
                let es = estilo(&sel);
                let otros: String = texto(td).replace(&texto(&sel), "");
                elementos(&sel, "option").iter().map(|o| medir(&texto(o), &es.fuente)).fold(0.0, f64::max) + 44.0 + medir(otros.trim(), &s.fuente)
            } else {
                let botones = elementos(td, "button, .btn").len() as f64;
                medir(&t, &s.fuente) + botones * 18.0
            };
            medidas.push(ancho + s.pad + 2.0);
        }
        medidas.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let tip = if medidas.is_empty() {
            0.0
        } else if interactivo {
            medidas[medidas.len() - 1]
        } else {
            tipico(&medidas)
        };
        let sin_cortar = if th.has_attribute("data-sin-cortar") && !medidas.is_empty() { medidas[medidas.len() - 1].min(220.0) } else { 0.0 };
        let ancho_min = th.get_attribute("data-ancho-min").map(|v| px(&v)).unwrap_or(0.0);
        let base = if interactivo { tip } else { tip.min(MAX_DATOS) };
        anchos.push(MIN_DATOS.max(ancho_min).max(min_cab).max(sin_cortar).max(base).round());
    }
    aplicar(tabla, &anchos);
}

/// Ajusta todas las tablas de planilla y de datos dentro del contenedor.
pub(crate) fn ajustar(cont: &Element) {
    for t in elementos(cont, "table.hoja") {
        ajustar_hoja(&t);
    }
    for t in elementos(cont, "table.datos") {
        ajustar_datos(&t);
    }
}

/// Al pasar el mouse por una celda cortada se ve el texto completo (más el `title` propio, si había otro).
pub(crate) fn titulo_cortado(ev: web_sys::MouseEvent) {
    let Some(el) = ev.target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
    let Some(td) = el
        .closest("table.hoja.ajustada td, table.hoja.ajustada th, table.datos.ajustada td, table.datos.ajustada th")
        .ok()
        .flatten()
    else {
        return;
    };
    if td.class_list().contains("editando") {
        return;
    }
    let propio = match td.get_attribute("data-titulo-propio") {
        Some(p) => p,
        None => {
            let p = td.get_attribute("title").unwrap_or_default();
            let _ = td.set_attribute("data-titulo-propio", &p);
            p
        }
    };
    let txt = texto(&td);
    let cortado = td.scroll_width() > td.client_width() + 1;
    let t = if cortado {
        if !propio.is_empty() && propio != txt {
            format!("{txt}\n{propio}")
        } else {
            txt
        }
    } else {
        propio
    };
    let _ = td.set_attribute("title", &t);
}
