//! Creador de anuncios (Comandancia): crear, editar y borrar los anuncios del Inicio. El banner lleva un fondo de color o
//! una foto subida desde la compu (bucket público `anuncios`); el texto se escribe con un editor con formato (HTML).
//!
//! Mejoras respecto del original:
//! - El HTML pasa por `limpiar_html` al cargarlo en el editor, al pegar, al cambiar a/desde el código, al guardar y al mostrar.
//! - Fotos huérfanas: si se subió la foto y después falla el guardado, la foto recién subida se borra del bucket; la foto
//!   vieja que se reemplaza se borra esperando el resultado (no "dispara y olvida").
//! - El oyente global de `selectionchange` se quita al salir de la vista (el original sumaba uno por visita).
//! - Enlaces con un modal propio (el original usaba `prompt()`).
//! - La foto achicada se controla contra el límite del bucket (3 MB) antes de subirla.
//! - La lista de publicados se actualiza en tiempo real si otra cuenta publica o borra.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

use crate::config;
use crate::estado::{app, Ruta};
use crate::modelos::{Anuncio, Miembro};
use crate::sb::rest::de;
use crate::sb::{storage, Error};
use crate::ui::anuncio::{abrir_anuncio, cuerpo_html, degradado, fecha_anuncio, foto_segura, limpiar_html, texto_plano, Banner, Firma, Tam, FONDOS_ANUNCIO};
use crate::ui::{abrir_modal, aviso, aviso_error, cerrar_modal_id, confirmar, fallo, valor, Vacio};
use crate::util::{fecha_media, hoy, window};

const BUCKET: &str = "anuncios";
const MAX_FOTO: f64 = 3.0 * 1024.0 * 1024.0;
const MAX_CUERPO: usize = 40000;

thread_local! {
    /// Última selección dentro del texto (los colores y el estilo le roban el foco).
    static RANGO: RefCell<Option<JsValue>> = const { RefCell::new(None) };
    /// Oyente de `selectionchange` (se quita al salir de la vista).
    static OYENTE: RefCell<Option<Closure<dyn FnMut()>>> = const { RefCell::new(None) };
    /// Foto elegida desde la compu, todavía sin subir.
    static FOTO_NUEVA: RefCell<Option<web_sys::Blob>> = const { RefCell::new(None) };
}

// ------------------------------------------------------------------ llamadas dinámicas al navegador

/// `obj.metodo(...args)` (para APIs del navegador que no están habilitadas en web-sys).
fn llamar(obj: &JsValue, metodo: &str, args: &[JsValue]) -> Result<JsValue, JsValue> {
    let f: js_sys::Function = js_sys::Reflect::get(obj, &metodo.into())?.dyn_into()?;
    let arr = js_sys::Array::new();
    for a in args {
        arr.push(a);
    }
    f.apply(obj, &arr)
}

fn documento() -> web_sys::Document {
    window().document().expect("sin document")
}

fn exec(cmd: &str, valor: Option<&str>) {
    let v = valor.map(JsValue::from_str).unwrap_or(JsValue::NULL);
    let _ = llamar(&documento(), "execCommand", &[cmd.into(), JsValue::FALSE, v]);
}

fn seleccion() -> Option<JsValue> {
    llamar(&window(), "getSelection", &[]).ok().filter(|s| !s.is_null() && !s.is_undefined())
}

/// Canvas → Blob del tipo pedido (None si el navegador no pudo).
async fn a_blob(canvas: &JsValue, tipo: &str, calidad: f64) -> Option<web_sys::Blob> {
    let c = canvas.clone();
    let tipo = tipo.to_string();
    let p = js_sys::Promise::new(&mut |resolver, _rechazar| {
        let cb = Closure::once_into_js(move |b: JsValue| {
            let _ = resolver.call1(&JsValue::NULL, &b);
        });
        let _ = llamar(&c, "toBlob", &[cb, JsValue::from_str(&tipo), JsValue::from_f64(calidad)]);
    });
    JsFuture::from(p).await.ok().and_then(|b| b.dyn_into::<web_sys::Blob>().ok())
}

/// Achica la foto antes de subirla (máx. 1600×1000, sin agrandar), WebP 0,85 o JPEG 0,85.
async fn achicar_foto(archivo: &web_sys::File) -> Result<web_sys::Blob, JsValue> {
    let prom: js_sys::Promise = llamar(&window(), "createImageBitmap", &[archivo.into()])?.dyn_into()?;
    let bmp = JsFuture::from(prom).await?;
    let num = |k: &str| js_sys::Reflect::get(&bmp, &k.into()).ok().and_then(|v| v.as_f64()).unwrap_or(0.0);
    let (w, h) = (num("width"), num("height"));
    if w <= 0.0 || h <= 0.0 {
        return Err(JsValue::from_str("imagen vacía"));
    }
    let k = 1f64.min(1600.0 / w).min(1000.0 / h);
    let (cw, ch) = ((w * k).round(), (h * k).round());
    let canvas: JsValue = documento().create_element("canvas")?.into();
    js_sys::Reflect::set(&canvas, &"width".into(), &cw.into())?;
    js_sys::Reflect::set(&canvas, &"height".into(), &ch.into())?;
    let ctx = llamar(&canvas, "getContext", &["2d".into()])?;
    llamar(&ctx, "drawImage", &[bmp.clone(), 0.into(), 0.into(), cw.into(), ch.into()])?;
    let _ = llamar(&bmp, "close", &[]);
    if let Some(b) = a_blob(&canvas, "image/webp", 0.85).await.filter(|b| b.type_() == "image/webp") {
        return Ok(b);
    }
    a_blob(&canvas, "image/jpeg", 0.85).await.ok_or_else(|| JsValue::from_str("sin blob"))
}

fn base36(mut n: u64) -> String {
    const D: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut v = vec![];
    while n > 0 {
        v.push(D[(n % 36) as usize]);
        n /= 36;
    }
    v.reverse();
    String::from_utf8(v).unwrap_or_default()
}

/// `{base36(ms)}-{8 al azar}.{webp|png|jpg}`
fn nombre_foto(tipo: &str) -> String {
    const D: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let azar: String = (0..8).map(|_| D[(js_sys::Math::random() * 36.0) as usize % 36] as char).collect();
    let ext = match tipo {
        "image/webp" => "webp",
        "image/png" => "png",
        _ => "jpg",
    };
    format!("{}-{azar}.{ext}", base36(js_sys::Date::now() as u64))
}

/// Fondo CSS de un anuncio (foto segura o degradé).
fn fondo_css(a: &Anuncio) -> String {
    match a.foto.as_deref().filter(|f| foto_segura(f)) {
        Some(f) => format!("url('{f}') center 30% / cover no-repeat"),
        None => degradado(&a.fondo),
    }
}

/// ¿El HTML limpio tiene algo para mostrar (texto, imagen o línea)?
fn tiene_contenido(h: &str) -> bool {
    !texto_plano(&h.replace("&nbsp;", " ")).trim().is_empty() || h.contains("<img") || h.contains("<hr")
}

/// HTML limpio con un salto de línea tras cada bloque (para el modo código).
fn html_legible(h: &str) -> String {
    let mut s = h.to_string();
    for t in ["</p>", "</h1>", "</h2>", "</h3>", "</h4>", "</h5>", "</h6>", "</li>", "</ul>", "</ol>", "</blockquote>", "</div>", "<br>", "<hr>"] {
        s = s.replace(t, &format!("{t}\n"));
    }
    s
}

// ------------------------------------------------------------------ editor con formato

#[derive(Clone, Copy)]
struct Editor {
    area: NodeRef<html::Div>,
    codigo: NodeRef<html::Textarea>,
    modo_codigo: RwSignal<bool>,
}

impl Editor {
    fn nuevo() -> Self {
        Editor { area: NodeRef::new(), codigo: NodeRef::new(), modo_codigo: RwSignal::new(false) }
    }

    /// Vuelve el foco al texto con la última selección.
    fn volver(&self) {
        let Some(area) = self.area.get_untracked() else { return };
        let _ = area.focus();
        if let (Some(r), Some(s)) = (RANGO.with(|r| r.borrow().clone()), seleccion()) {
            let _ = llamar(&s, "removeAllRanges", &[]);
            let _ = llamar(&s, "addRange", &[r]);
        }
    }

    fn hacer(&self, cmd: &str, valor: Option<&str>) {
        if self.modo_codigo.get_untracked() {
            return;
        }
        self.volver();
        exec("styleWithCSS", Some("true"));
        exec(cmd, valor);
    }

    /// HTML limpio del editor, o `""` si no tiene texto ni imagen/línea.
    fn html(&self) -> String {
        let crudo = if self.modo_codigo.get_untracked() {
            self.codigo.get_untracked().map(|c| c.value()).unwrap_or_default()
        } else {
            self.area.get_untracked().map(|a| a.inner_html()).unwrap_or_default()
        };
        let h = limpiar_html(&crudo);
        if tiene_contenido(&h) {
            h
        } else {
            String::new()
        }
    }

    fn poner(&self, h: &str) {
        if let Some(a) = self.area.get_untracked() {
            a.set_inner_html(&if h.is_empty() { String::new() } else { limpiar_html(h) });
        }
        if let Some(c) = self.codigo.get_untracked() {
            c.set_value("");
        }
        RANGO.with(|r| *r.borrow_mut() = None);
        self.modo_codigo.set(false);
    }

    fn alternar_codigo(&self) {
        let (Some(area), Some(codigo)) = (self.area.get_untracked(), self.codigo.get_untracked()) else { return };
        if self.modo_codigo.get_untracked() {
            area.set_inner_html(&limpiar_html(&codigo.value()));
            self.modo_codigo.set(false);
            let _ = area.focus();
        } else {
            codigo.set_value(&html_legible(&limpiar_html(&area.inner_html())));
            self.modo_codigo.set(true);
            let _ = codigo.focus();
        }
    }
}

fn ico(p: &str) -> String {
    format!(r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{p}</svg>"#)
}

const ICO_UL: &str = r#"<circle cx="5" cy="7" r="1.3"/><circle cx="5" cy="12" r="1.3"/><circle cx="5" cy="17" r="1.3"/><path d="M9 7h11M9 12h11M9 17h11"/>"#;
const ICO_OL: &str = r#"<path d="M4 5h1.5v4M4 9h3M4 14.5c0-1 2.8-1.2 2.8.3 0 1-2.8 2.2-2.8 3.2h3M10 7h10M10 12h10M10 17h10"/>"#;
const ICO_IZQ: &str = r#"<path d="M4 6h16M4 10h10M4 14h16M4 18h10"/>"#;
const ICO_CENTRO: &str = r#"<path d="M4 6h16M7 10h10M4 14h16M7 18h10"/>"#;
const ICO_DER: &str = r#"<path d="M4 6h16M10 10h10M4 14h16M10 18h10"/>"#;
const ICO_LINK: &str = r#"<path d="M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1"/><path d="M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1"/>"#;
const ICO_LINEA: &str = r#"<path d="M4 12h16"/>"#;
const ICO_LIMPIAR: &str = r#"<path d="M6 5h12M12 5l-3 14M15 15l5 5M20 15l-5 5"/>"#;

#[component]
fn EditorRico(ed: Editor) -> impl IntoView {
    let modo = ed.modo_codigo;
    let bloque = NodeRef::<html::Select>::new();

    // Guarda la selección mientras está dentro del texto.
    let area = ed.area;
    let oyente = Closure::<dyn FnMut()>::new(move || {
        let Some(a) = area.try_get_untracked().flatten() else { return };
        let Some(s) = seleccion() else { return };
        let n = js_sys::Reflect::get(&s, &"rangeCount".into()).ok().and_then(|v| v.as_f64()).unwrap_or(0.0);
        if n < 1.0 {
            return;
        }
        let ancla = js_sys::Reflect::get(&s, &"anchorNode".into()).ok().and_then(|v| v.dyn_into::<web_sys::Node>().ok());
        if ancla.map(|x| a.contains(Some(&x))).unwrap_or(false) {
            if let Ok(r) = llamar(&s, "getRangeAt", &[0.into()]).and_then(|r| llamar(&r, "cloneRange", &[])) {
                RANGO.with(|x| *x.borrow_mut() = Some(r));
            }
        }
    });
    let _ = documento().add_event_listener_with_callback("selectionchange", oyente.as_ref().unchecked_ref());
    OYENTE.with(|o| {
        if let Some(viejo) = o.borrow_mut().replace(oyente) {
            let _ = documento().remove_event_listener_with_callback("selectionchange", viejo.as_ref().unchecked_ref());
        }
    });
    on_cleanup(|| {
        OYENTE.with(|o| {
            if let Some(c) = o.borrow_mut().take() {
                let _ = documento().remove_event_listener_with_callback("selectionchange", c.as_ref().unchecked_ref());
            }
        });
        RANGO.with(|r| *r.borrow_mut() = None);
    });

    // No sacar el foco del texto al tocar un botón de la barra.
    let no_robar_foco = move |ev: web_sys::MouseEvent| {
        let es_boton = ev.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()).and_then(|el| el.closest("button").ok().flatten()).is_some();
        if es_boton {
            ev.prevent_default();
        }
    };
    // Lo pegado de otro lado entra limpio (sin estilos raros ni scripts).
    let pegar = move |ev: web_sys::ClipboardEvent| {
        let v: &JsValue = ev.as_ref();
        let Ok(datos) = js_sys::Reflect::get(v, &"clipboardData".into()) else { return };
        if datos.is_null() || datos.is_undefined() {
            return;
        }
        let h = llamar(&datos, "getData", &["text/html".into()]).ok().and_then(|x| x.as_string()).unwrap_or_default();
        if h.is_empty() {
            return;
        }
        ev.prevent_default();
        exec("insertHTML", Some(&limpiar_html(&h)));
    };
    let boton = move |cmd: &'static str, titulo: &'static str, contenido: String| {
        view! { <button type="button" title=titulo disabled=move || modo.get() on:click=move |_| ed.hacer(cmd, None) inner_html=contenido></button> }
    };

    view! {
        <div class="er-barra" role="toolbar" aria-label="Formato del texto" on:mousedown=no_robar_foco>
            <select title="Estilo del párrafo" aria-label="Estilo del párrafo" node_ref=bloque disabled=move || modo.get()
                on:change=move |ev| {
                    let v = valor(&ev);
                    ed.hacer("formatBlock", Some(&v));
                    if let Some(s) = bloque.get_untracked() { s.set_value("p"); }
                }>
                <option value="p">"Normal"</option>
                <option value="h2">"Título"</option>
                <option value="h3">"Subtítulo"</option>
                <option value="blockquote">"Cita"</option>
            </select>
            <span class="er-sep"></span>
            {boton("bold", "Negrita (Ctrl+B)", "<b>B</b>".into())}
            {boton("italic", "Cursiva (Ctrl+I)", "<i>I</i>".into())}
            {boton("underline", "Subrayado (Ctrl+U)", "<u>U</u>".into())}
            {boton("strikeThrough", "Tachado", "<s>S</s>".into())}
            <span class="er-sep"></span>
            <label class="er-color" title="Color de la letra"><span>"A"</span>
                <input type="color" value="#ef4444" disabled=move || modo.get() on:input=move |ev| ed.hacer("foreColor", Some(&valor(&ev)))/>
            </label>
            <label class="er-color resaltar" title="Resaltar"><span>"A"</span>
                <input type="color" value="#facc15" disabled=move || modo.get() on:input=move |ev| ed.hacer("hiliteColor", Some(&valor(&ev)))/>
            </label>
            <span class="er-sep"></span>
            {boton("insertUnorderedList", "Lista con viñetas", ico(ICO_UL))}
            {boton("insertOrderedList", "Lista numerada", ico(ICO_OL))}
            <span class="er-sep"></span>
            {boton("justifyLeft", "Alinear a la izquierda", ico(ICO_IZQ))}
            {boton("justifyCenter", "Centrar", ico(ICO_CENTRO))}
            {boton("justifyRight", "Alinear a la derecha", ico(ICO_DER))}
            <span class="er-sep"></span>
            <button type="button" title="Enlace" disabled=move || modo.get() on:click=move |_| pedir_enlace(ed) inner_html=ico(ICO_LINK)></button>
            {boton("insertHorizontalRule", "Línea separadora", ico(ICO_LINEA))}
            {boton("removeFormat", "Quitar formato", ico(ICO_LIMPIAR))}
            <button type="button" class="er-html" class:activo=move || modo.get() title="Ver y editar el código HTML (con CSS)"
                on:click=move |_| ed.alternar_codigo()>"</>"</button>
        </div>
        <div class="er-area anuncio-cuerpo" contenteditable="true" role="textbox" aria-multiline="true" aria-label="Texto del anuncio"
            node_ref=ed.area hidden=move || modo.get() on:paste=pegar></div>
        <textarea class="er-codigo mono" spellcheck="false" aria-label="Código HTML del anuncio" node_ref=ed.codigo hidden=move || !modo.get()></textarea>
    }
}

/// Pide la dirección del enlace en un modal (el original usaba `prompt()`).
fn pedir_enlace(ed: Editor) {
    let mid = Arc::new(AtomicU64::new(0));
    let m2 = mid.clone();
    let id = abrir_modal("Enlace", "", move || {
        let url = RwSignal::new("https://".to_string());
        let (m3, m4) = (m2.clone(), m2.clone());
        let enviar = move |ev: web_sys::SubmitEvent| {
            ev.prevent_default();
            let u = url.get_untracked().trim().to_string();
            let l = u.to_lowercase();
            let ok = (l.starts_with("https://") && u.len() > 8 || l.starts_with("http://") && u.len() > 7) && !u.chars().any(char::is_whitespace);
            if !ok {
                aviso_error("Poné una dirección que empiece con https://");
                return;
            }
            cerrar_modal_id(m3.load(Ordering::Relaxed));
            ed.hacer("createLink", Some(&u));
        };
        view! {
            <form on:submit=enviar>
                <label class="campo"><span>"Dirección del enlace (https://...)"</span>
                    <input type="url" required prop:value=move || url.get() on:input=move |ev| url.set(valor(&ev))/>
                </label>
                <div class="modal-pie">
                    <button type="button" class="btn" on:click=move |_| cerrar_modal_id(m4.load(Ordering::Relaxed))>"Cancelar"</button>
                    <button class="btn primario">"Insertar"</button>
                </div>
            </form>
        }
        .into_any()
    });
    mid.store(id, Ordering::Relaxed);
}

// ------------------------------------------------------------------ vista

#[derive(Clone, Copy)]
struct Form {
    editando: RwSignal<Option<i64>>,
    creado_en: RwSignal<String>,
    titulo: RwSignal<String>,
    etiqueta: RwSignal<String>,
    bajada: RwSignal<String>,
    /// comandancia | propia | original
    firma: RwSignal<String>,
    firma_original: RwSignal<Option<i64>>,
    fondo: RwSignal<String>,
    /// Foto elegida para el banner (None = fondo de color).
    foto: RwSignal<Option<String>>,
    /// La que ya tenía el anuncio que se edita.
    foto_guardada: RwSignal<Option<String>>,
    /// URL local (blob:) de la foto nueva, todavía sin subir.
    foto_nueva: RwSignal<Option<String>>,
    ed: Editor,
}

impl Form {
    fn soltar_foto_nueva(&self) {
        if let Some(u) = self.foto_nueva.get_untracked() {
            let _ = web_sys::Url::revoke_object_url(&u);
        }
        self.foto_nueva.set(None);
        FOTO_NUEVA.with(|f| *f.borrow_mut() = None);
    }

    fn cargar(&self, a: Option<&Anuncio>) {
        let mi = app().mi_miembro_id();
        self.editando.set(a.map(|a| a.id));
        self.creado_en.set(a.map(|a| a.creado_en.clone()).unwrap_or_default());
        self.titulo.set(a.map(|a| a.titulo.clone()).unwrap_or_default());
        self.etiqueta.set(a.map(|a| a.etiqueta.clone()).unwrap_or_default());
        self.bajada.set(a.map(|a| a.bajada.clone()).unwrap_or_default());
        let original = a.and_then(|a| a.autor_miembro).filter(|m| Some(*m) != mi);
        self.firma_original.set(original);
        let firma = if original.is_some() {
            "original"
        } else if a.and_then(|a| a.autor_miembro).is_some() && mi.is_some() {
            "propia"
        } else {
            "comandancia"
        };
        self.firma.set(firma.into());
        self.ed.poner(&a.map(|a| cuerpo_html(&a.cuerpo)).unwrap_or_default());
        let fondo = a.map(|a| a.fondo.clone()).filter(|f| FONDOS_ANUNCIO.iter().any(|x| x.0 == f)).unwrap_or_else(|| "carmesi".into());
        self.fondo.set(fondo);
        self.soltar_foto_nueva();
        let guardada = a.and_then(|a| a.foto.clone()).filter(|f| foto_segura(f));
        self.foto_guardada.set(guardada.clone());
        self.foto.set(guardada);
    }
}

#[component]
pub fn CreadorAnuncios(ruta: Ruta) -> impl IntoView {
    let _ = ruta;
    let anuncios = RwSignal::new(Vec::<Anuncio>::new());
    let miembros = RwSignal::new(Arc::new(HashMap::<i64, Miembro>::new()));
    let ids_bu = RwSignal::new(Arc::new(HashSet::<i64>::new()));
    let listo = RwSignal::new(false);
    let guardando = RwSignal::new(false);
    let subiendo = RwSignal::new(false);
    let archivo = NodeRef::<html::Input>::new();
    let f = Form {
        editando: RwSignal::new(None),
        creado_en: RwSignal::new(String::new()),
        titulo: RwSignal::new(String::new()),
        etiqueta: RwSignal::new(String::new()),
        bajada: RwSignal::new(String::new()),
        firma: RwSignal::new("comandancia".into()),
        firma_original: RwSignal::new(None),
        fondo: RwSignal::new("carmesi".into()),
        foto: RwSignal::new(None),
        foto_guardada: RwSignal::new(None),
        foto_nueva: RwSignal::new(None),
        ed: Editor::nuevo(),
    };
    FOTO_NUEVA.with(|x| *x.borrow_mut() = None);
    on_cleanup(move || {
        if let Some(u) = f.foto_nueva.try_get_untracked().flatten() {
            let _ = web_sys::Url::revoke_object_url(&u);
        }
        FOTO_NUEVA.with(|x| *x.borrow_mut() = None);
    });

    let recargar_lista = move || {
        spawn_local(async move {
            match crate::api::listar_anuncios(100).await {
                Ok(l) => {
                    anuncios.try_set(l);
                }
                Err(e) => fallo(&e),
            }
        });
    };
    spawn_local(async move {
        let (l, ms, bu) = futures::join!(crate::api::listar_anuncios(100), crate::api::listar_miembros(), crate::estado::ids_bu());
        match l {
            Ok(l) => {
                anuncios.try_set(l);
            }
            Err(e) => fallo(&e),
        }
        miembros.try_set(Arc::new(ms.unwrap_or_default().into_iter().map(|m| (m.id, m)).collect()));
        ids_bu.try_set(bu);
        listo.try_set(true);
    });
    crate::sb::realtime::suscribir_vista(&["anuncios"], move || recargar_lista());

    let mi = app().mi_miembro_id();
    let yo = move || mi.and_then(|id| miembros.with(|m| m.get(&id).cloned()));
    let nombre_de = move |id: i64| miembros.with_untracked(|m| m.get(&id).map(|m| m.nombre_completo())).unwrap_or_else(|| "otra persona".into());

    // Lo que se ve en la vista previa (y lo que se guarda).
    let datos = move || {
        let firma = f.firma.get();
        let (autor_miembro, autor_nombre) = match firma.as_str() {
            "propia" => (mi, yo().map(|m| m.nombre_completo()).unwrap_or_else(|| "Comandancia 21st".into())),
            "original" => (f.firma_original.get(), f.firma_original.get().map(nombre_de).unwrap_or_default()),
            _ => (None, "Comandancia 21st".into()),
        };
        Anuncio {
            id: f.editando.get().unwrap_or(0),
            titulo: f.titulo.get(),
            etiqueta: f.etiqueta.get().trim().to_uppercase(),
            bajada: f.bajada.get().trim().to_string(),
            autor_miembro,
            autor_nombre,
            fondo: f.fondo.get(),
            foto: f.foto.get(),
            creado_en: f.creado_en.get(),
            ..Default::default()
        }
    };

    let previa = move || {
        let d = datos();
        let fecha = if d.creado_en.is_empty() { fecha_media(hoy()) } else { fecha_anuncio(&d) };
        let (ms, bu) = (miembros.get(), ids_bu.get());
        view! {
            <Banner anuncio=d.clone() tam=Tam::Grande/>
            <div class="anuncio-ampliado-meta"><Firma anuncio=d miembros=ms ids_bu=bu/><span>{fecha}</span></div>
        }
    };

    let elegir_archivo = move |_| {
        let Some(inp) = archivo.get_untracked() else { return };
        let arch = inp.files().and_then(|l| l.get(0));
        inp.set_value("");
        let Some(arch) = arch else { return };
        if !arch.type_().starts_with("image/") {
            aviso_error("Elegí una imagen (JPG, PNG o WebP).");
            return;
        }
        spawn_local(async move {
            match achicar_foto(&arch).await {
                Ok(blob) if blob.size() > MAX_FOTO => aviso_error("La foto pesa más de 3 MB aun achicada. Probá con otra."),
                Ok(blob) => {
                    let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else {
                        aviso_error("No pude abrir esa imagen. Probá con otra.");
                        return;
                    };
                    if f.foto_nueva.try_get_untracked().is_none() {
                        let _ = web_sys::Url::revoke_object_url(&url);
                        return; // la vista ya se cerró
                    }
                    f.soltar_foto_nueva();
                    FOTO_NUEVA.with(|x| *x.borrow_mut() = Some(blob));
                    f.foto_nueva.set(Some(url.clone()));
                    f.foto.set(Some(url));
                }
                Err(_) => aviso_error("No pude abrir esa imagen. Probá con otra."),
            }
        });
    };

    let guardar = move |ev: web_sys::SubmitEvent| {
        ev.prevent_default();
        if guardando.get_untracked() {
            return;
        }
        let d = datos();
        let titulo = d.titulo.trim().to_string();
        let cuerpo = f.ed.html();
        if titulo.is_empty() {
            aviso_error("Poné el título.");
            return;
        }
        if cuerpo.chars().count() > MAX_CUERPO {
            aviso_error("El texto es demasiado largo. Acortalo un poco.");
            return;
        }
        let editando = f.editando.get_untracked();
        let foto_vieja = f.foto_guardada.get_untracked();
        let sube = f.foto_nueva.get_untracked().is_some() && f.foto_nueva.get_untracked() == d.foto;
        guardando.set(true);
        spawn_local(async move {
            let mut foto = d.foto.clone();
            let mut subida: Option<String> = None;
            if sube {
                let blob = FOTO_NUEVA.with(|x| x.borrow().clone());
                let Some(blob) = blob else {
                    guardando.try_set(false);
                    return;
                };
                subiendo.try_set(true);
                match storage::subir(BUCKET, &nombre_foto(&blob.type_()), blob).await {
                    Ok(u) => {
                        foto = Some(u.clone());
                        subida = Some(u);
                    }
                    Err(e) => {
                        fallo(&e);
                        subiendo.try_set(false);
                        guardando.try_set(false);
                        return;
                    }
                }
                subiendo.try_set(false);
            }
            let cuerpo_json = json!({
                "titulo": titulo,
                "etiqueta": d.etiqueta,
                "bajada": d.bajada,
                "autor_miembro": d.autor_miembro,
                "autor_nombre": d.autor_nombre,
                "fondo": d.fondo,
                "foto": foto,
                "cuerpo": cuerpo,
            });
            let r: Result<Vec<Anuncio>, Error> = match editando {
                Some(id) => de("anuncios").eq("id", id).update(&cuerpo_json).await,
                None => de("anuncios").insert(&cuerpo_json).await,
            };
            match r.and_then(|mut v| v.pop().ok_or_else(|| Error::nuevo("No tenés permiso para hacer esto."))) {
                Ok(g) => {
                    // La foto vieja ya no se usa.
                    if let Some(v) = foto_vieja.filter(|v| Some(v) != g.foto.as_ref()) {
                        if let Err(e) = storage::borrar_por_url(BUCKET, &v).await {
                            leptos::logging::warn!("No se pudo borrar la foto vieja: {}", e.mensaje);
                        }
                    }
                    anuncios.try_update(|l| {
                        l.retain(|a| a.id != g.id);
                        l.push(g);
                        l.sort_by(|a, b| b.creado_en.cmp(&a.creado_en));
                    });
                    aviso(if editando.is_some() { "Anuncio actualizado." } else { "Anuncio publicado. Ya se ve en el Inicio." });
                    if f.editando.try_get_untracked().is_some() {
                        f.cargar(None);
                    }
                }
                Err(e) => {
                    // No dejar fotos huérfanas en el bucket.
                    if let Some(u) = subida {
                        let _ = storage::borrar_por_url(BUCKET, &u).await;
                    }
                    fallo(&e);
                }
            }
            guardando.try_set(false);
        });
    };

    let borrar = move |a: Anuncio| {
        spawn_local(async move {
            let msj = format!("¿Borrar \"{}\"? Deja de verse en el Inicio. No se puede deshacer.", a.titulo);
            if !confirmar("Borrar anuncio", &msj, "Borrar").await {
                return;
            }
            match de("anuncios").eq("id", a.id).delete().await {
                Ok(()) => {
                    if let Some(u) = a.foto.as_deref() {
                        if let Err(e) = storage::borrar_por_url(BUCKET, u).await {
                            leptos::logging::warn!("No se pudo borrar la foto: {}", e.mensaje);
                        }
                    }
                    anuncios.try_update(|l| l.retain(|x| x.id != a.id));
                    aviso("Anuncio borrado.");
                    if f.editando.try_get_untracked() == Some(Some(a.id)) {
                        f.cargar(None);
                    }
                }
                Err(e) => fallo(&e),
            }
        });
    };

    let lista = move || {
        let l = anuncios.get();
        if l.is_empty() {
            return view! { <div class="vacio-chico">"Todavía no hay anuncios."</div> }.into_any();
        }
        let editando = f.editando.get();
        l.into_iter()
            .map(|a| {
                let (av, ae, ab) = (a.clone(), a.clone(), a.clone());
                view! {
                    <div class="anc-item" class:activo=editando == Some(a.id)>
                        <span class="anc-muestra" style=format!("background:{}", fondo_css(&a))></span>
                        <div class="anc-item-txt"><strong>{a.titulo.clone()}</strong><span class="tenue">{fecha_anuncio(&a)}</span></div>
                        <button type="button" class="btn-link" on:click=move |_| abrir_anuncio(av.clone(), miembros.get_untracked(), ids_bu.get_untracked())>"Ver"</button>
                        <button type="button" class="btn-link" on:click=move |_| {
                            f.cargar(Some(&ae));
                            if let Some(t) = documento().query_selector("#form-anc input[name=titulo]").ok().flatten().and_then(|x| x.dyn_into::<web_sys::HtmlElement>().ok()) {
                                let _ = t.focus();
                            }
                        }>"Editar"</button>
                        <button type="button" class="btn-link peligro" on:click=move |_| borrar(ab.clone())>"Borrar"</button>
                    </div>
                }
            })
            .collect_view()
            .into_any()
    };

    let opciones_firma = move || {
        let yo = yo();
        let orig = f.firma_original.get();
        let sel = move |k: &'static str| move || f.firma.get() == k;
        view! {
            <option value="comandancia" prop:selected=sel("comandancia")>"Comandancia 21st"</option>
            {yo.map(|m| view! { <option value="propia" prop:selected=sel("propia")>{format!("{} (vos)", m.nombre_completo())}</option> })}
            {orig.map(|id| view! { <option value="original" prop:selected=sel("original")>{format!("{} (firma actual)", nombre_de(id))}</option> })}
        }
    };

    let fondos = move || FONDOS_ANUNCIO
        .iter()
        .map(|(k, nombre, _)| {
            let k = *k;
            view! {
                <button type="button" title=*nombre aria-label=*nombre style=format!("background:{}", degradado(k))
                    class:activo=move || f.foto.get().is_none() && f.fondo.get() == k
                    on:click=move |_| { f.fondo.set(k.to_string()); f.foto.set(None); }></button>
            }
        })
        .collect_view();
    let foto_propia = move || {
        let u = f.foto_nueva.get().or_else(|| f.foto_guardada.get()).filter(|u| foto_segura(u))?;
        let u2 = u.clone();
        Some(view! {
            <button type="button" title="Tu foto" aria-label="Tu foto" style=format!("background:url('{u}') center / cover")
                class:activo=move || f.foto.get().is_some() on:click=move |_| f.foto.set(Some(u2.clone()))></button>
        })
    };

    view! {
        <Show when=move || listo.get() fallback=|| view! { <Vacio texto="Cargando…"/> }>
            <div class="anuncios-cmd">
                <section class="tarjeta">
                    <header class="nom-cabecera">
                        <span class="nom-icono" inner_html=config::svg_icono("anuncios_cmd", "✉")></span>
                        <div>
                            <h2 id="anc-titulo-form">{move || if f.editando.get().is_some() { "Editar anuncio" } else { "Nuevo anuncio" }}</h2>
                            <p>"Sale en el Inicio. El último publicado va primero."</p>
                        </div>
                    </header>
                    <form id="form-anc" on:submit=guardar>
                        <label class="campo"><span>"Título"</span>
                            <input name="titulo" maxlength="120" required autocomplete="off" prop:value=move || f.titulo.get() on:input=move |ev| f.titulo.set(valor(&ev))/>
                        </label>
                        <div class="fila-campos">
                            <label class="campo"><span>"Etiqueta "<small class="tenue">"(opcional, ej. EVENTOS)"</small></span>
                                <input name="etiqueta" maxlength="30" autocomplete="off" prop:value=move || f.etiqueta.get() on:input=move |ev| f.etiqueta.set(valor(&ev))/>
                            </label>
                            <label class="campo"><span>"Firmar como"</span>
                                <select name="firma" on:change=move |ev| f.firma.set(valor(&ev))>{opciones_firma}</select>
                            </label>
                        </div>
                        <label class="campo"><span>"Subtítulo "<small class="tenue">"(opcional; una frase debajo del título)"</small></span>
                            <input name="bajada" maxlength="200" autocomplete="off" prop:value=move || f.bajada.get() on:input=move |ev| f.bajada.set(valor(&ev))/>
                        </label>
                        <div class="campo"><span>"Foto del anuncio"</span>
                            <div class="anc-fondos" id="anc-fondos">
                                {fondos()}
                                <span id="anc-foto-propia">{foto_propia}</span>
                                <button type="button" class="anc-mas" id="anc-mas" title="Subir una foto desde tu computadora" aria-label="Subir una foto desde tu computadora"
                                    on:click=move |_| if let Some(i) = archivo.get_untracked() { i.click(); }>"+"</button>
                            </div>
                            <input type="file" id="anc-archivo" accept="image/jpeg,image/png,image/webp" hidden node_ref=archivo on:change=elegir_archivo/>
                            <span class="ayuda-campo">"Tocá "<b>"+"</b>" para subir una foto desde tu computadora (JPG, PNG o WebP). Se acomoda sola al banner."</span>
                        </div>
                        <div class="campo"><span>"Texto"</span><div class="editor-rico" id="anc-editor"><EditorRico ed=f.ed/></div></div>
                        <div class="deb-acciones">
                            <button class="btn primario" id="anc-guardar" disabled=move || guardando.get()>
                                {move || if subiendo.get() { "Subiendo foto…" } else if f.editando.get().is_some() { "Guardar cambios" } else { "Publicar" }}
                            </button>
                            <button type="button" class="btn" id="anc-cancelar" hidden=move || f.editando.get().is_none() on:click=move |_| f.cargar(None)>"Cancelar edición"</button>
                        </div>
                    </form>
                </section>
                <div class="anuncios-cmd-lado">
                    <section class="tarjeta">
                        <h3>"Vista previa"</h3>
                        <div id="anc-previa">{previa}</div>
                        <p class="ayuda-campo">"Así se ve el banner. En el Inicio sale con el principio del texto; tocándolo se abre en grande."</p>
                    </section>
                    <section class="tarjeta">
                        <h3>"Publicados"</h3>
                        <div id="anc-lista">{lista}</div>
                    </section>
                </div>
            </div>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utilidades() {
        assert_eq!(base36(0), "0");
        assert_eq!(base36(35), "z");
        assert_eq!(base36(36), "10");
        assert!(html_legible("<p>a</p><p>b</p>").contains("</p>\n<p>"));
    }
}
