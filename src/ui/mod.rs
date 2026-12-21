//! Componentes globales: avisos (toasts), modales apilables con confirmación, retratos, selector de fecha, anuncios.

pub mod anuncio;
pub mod fecha;
pub mod retrato;

use std::cell::OnceCell;
use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use leptos::ev;
use leptos::prelude::*;

use crate::sb::Error;

// ------------------------------------------------------------------ avisos

#[derive(Clone, Debug, PartialEq)]
pub struct Aviso {
    id: u64,
    texto: String,
    error: bool,
}

#[derive(Clone, Copy)]
struct Globales {
    avisos: RwSignal<Vec<Aviso>>,
    modales: RwSignal<Vec<Modal>>,
    contador: StoredValue<u64>,
}

thread_local! {
    static G: OnceCell<Globales> = const { OnceCell::new() };
}

/// Crea los contenedores globales (una vez, en el componente raíz).
pub fn crear_globales() {
    G.with(|g| {
        let _ = g.set(Globales { avisos: RwSignal::new(vec![]), modales: RwSignal::new(vec![]), contador: StoredValue::new(1) });
    });
}

fn g() -> Globales {
    G.with(|g| *g.get().expect("globales no creados"))
}

fn nuevo_id() -> u64 {
    let c = g().contador;
    let id = c.get_value();
    c.set_value(id + 1);
    id
}

fn mostrar_aviso(texto: String, error: bool) {
    let id = nuevo_id();
    let avisos = g().avisos;
    avisos.update(|a| a.push(Aviso { id, texto, error }));
    let dura = if error { 5000 } else { 2600 };
    wasm_bindgen_futures::spawn_local(async move {
        gloo_timers::future::TimeoutFuture::new(dura).await;
        avisos.update(|a| a.retain(|x| x.id != id));
    });
}

/// Aviso normal.
pub fn aviso(texto: impl Into<String>) {
    mostrar_aviso(texto.into(), false);
}
/// Aviso de error (rojo, dura más).
pub fn aviso_error(texto: impl Into<String>) {
    mostrar_aviso(texto.into(), true);
}
/// Muestra un error de la API.
pub fn fallo(e: &Error) {
    leptos::logging::error!("{}", e.mensaje);
    aviso_error(e.mensaje.clone());
}

#[component]
pub fn Avisos() -> impl IntoView {
    let avisos = g().avisos;
    view! {
        <div id="avisos" class="avisos" role="status" aria-live="polite">
            <For each=move || avisos.get() key=|a| a.id let:a>
                <div class="aviso" class:error=a.error>{a.texto}</div>
            </For>
        </div>
    }
}

// ------------------------------------------------------------------ modales

type Respuesta = Arc<Mutex<Option<oneshot::Sender<bool>>>>;

#[derive(Clone)]
struct Modal {
    id: u64,
    titulo: String,
    clase: &'static str,
    vista: ViewFn,
    respuesta: Option<Respuesta>,
}

/// Abre un modal (se apilan: una confirmación encima de otro modal no lo destruye).
/// `clase`: "" | "modal-config" | "modal-anuncio" | otra variante del CSS.
pub fn abrir_modal(titulo: impl Into<String>, clase: &'static str, vista: impl Fn() -> AnyView + Send + Sync + 'static) -> u64 {
    let id = nuevo_id();
    g().modales.update(|m| m.push(Modal { id, titulo: titulo.into(), clase, vista: ViewFn::from(vista), respuesta: None }));
    enfocar_primero();
    id
}

/// Cierra el modal de arriba (si era una confirmación, responde "no").
pub fn cerrar_modal() {
    let mut quitado = None;
    g().modales.update(|m| quitado = m.pop());
    if let Some(Modal { respuesta: Some(r), .. }) = quitado {
        if let Some(tx) = r.lock().unwrap().take() {
            let _ = tx.send(false);
        }
    }
}

/// Cierra un modal puntual.
pub fn cerrar_modal_id(id: u64) {
    g().modales.update(|m| m.retain(|x| x.id != id));
}

/// Cierra todos los modales (al salir de la cuenta).
pub fn cerrar_todos() {
    while hay_modal() {
        cerrar_modal();
    }
}

pub fn hay_modal() -> bool {
    g().modales.with_untracked(|m| !m.is_empty())
}

fn enfocar_primero() {
    wasm_bindgen_futures::spawn_local(async {
        gloo_timers::future::TimeoutFuture::new(0).await;
        use wasm_bindgen::JsCast;
        let doc = crate::util::window().document().unwrap();
        let lista = doc.query_selector_all(".modal-fondo:last-of-type .modal-cuerpo-actual :is(input,select,textarea,button.primario)");
        if let Ok(l) = lista {
            if let Some(el) = l.item(0).and_then(|n| n.dyn_into::<web_sys::HtmlElement>().ok()) {
                let _ = el.focus();
            }
        }
    });
}

/// Pregunta y espera la respuesta. Cerrar con ✕, Escape o clic afuera = "no" (el original quedaba colgado).
pub async fn confirmar(titulo: &str, mensaje: &str, boton: &str) -> bool {
    let (tx, rx) = oneshot::channel::<bool>();
    let resp: Respuesta = Arc::new(Mutex::new(Some(tx)));
    let id = nuevo_id();
    let (r1, r2) = (resp.clone(), resp.clone());
    let mensaje = mensaje.to_string();
    let boton = boton.to_string();
    let responder = move |r: &Respuesta, si: bool| {
        if let Some(tx) = r.lock().unwrap().take() {
            let _ = tx.send(si);
        }
    };
    let vista = move || {
        let (r1, r2) = (r1.clone(), r2.clone());
        view! {
            <p style="line-height:1.5;margin:0 0 4px">{mensaje.clone()}</p>
            <div class="modal-pie">
                <button class="btn" on:click=move |_| { responder(&r1, false); cerrar_modal_id(id); }>"Cancelar"</button>
                <button class="btn primario" on:click=move |_| { responder(&r2, true); cerrar_modal_id(id); }>{boton.clone()}</button>
            </div>
        }
        .into_any()
    };
    g().modales.update(|m| m.push(Modal { id, titulo: titulo.to_string(), clase: "", vista: ViewFn::from(vista), respuesta: Some(resp) }));
    enfocar_primero();
    rx.await.unwrap_or(false)
}

#[component]
pub fn Modales() -> impl IntoView {
    let modales = g().modales;
    // Escape cierra el de arriba.
    let _h = window_event_listener(ev::keydown, move |e| {
        if e.key() == "Escape" && hay_modal() {
            e.prevent_default();
            cerrar_modal();
        }
    });
    view! {
        <For each=move || modales.get() key=|m| m.id let:m>
            {
                let clase = format!("modal {}", m.clase);
                let vista = m.vista.clone();
                view! {
                    <div class="modal-fondo" on:click=move |e| {
                        use wasm_bindgen::JsCast;
                        let es_fondo = e.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()).map(|el| el.class_list().contains("modal-fondo")).unwrap_or(false);
                        if es_fondo { cerrar_modal(); }
                    }>
                        <div class=clase role="dialog" aria-modal="true">
                            <header>
                                <h2>{m.titulo.clone()}</h2>
                                <button class="btn-icono" aria-label="Cerrar" on:click=move |_| cerrar_modal()>"✕"</button>
                            </header>
                            <div id="modal-cuerpo" class="modal-cuerpo-actual">{move || vista.run()}</div>
                        </div>
                    </div>
                }
            }
        </For>
    }
}

// ------------------------------------------------------------------ pequeños componentes comunes

/// Mensaje centrado gris ("Cargando…", "No hay datos.").
#[component]
pub fn Vacio(#[prop(into)] texto: String) -> impl IntoView {
    view! { <div class="vacio">{texto}</div> }
}

/// Tarjeta "Sin acceso".
#[component]
pub fn SinAcceso(#[prop(into)] titulo: String, #[prop(into)] texto: String) -> impl IntoView {
    view! { <div class="sin-acceso tarjeta"><h2>{titulo}</h2><p>{texto}</p></div> }
}

/// Valor del input/select/textarea que disparó el evento.
pub fn valor(e: &web_sys::Event) -> String {
    event_target_value(e)
}

/// ¿Está tildado el checkbox que disparó el evento?
pub fn tildado(e: &web_sys::Event) -> bool {
    event_target_checked(e)
}
