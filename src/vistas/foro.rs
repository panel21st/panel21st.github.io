//! Reporte de bugs (tablas `foro_temas` / `foro_comentarios`): cualquiera crea reportes, solo el Administrador Web responde.
//!
//! Mejoras respecto del original:
//! - Textos coherentes: todo dice "reporte" (el original mezclaba "+ Nuevo tema" con el botón "+ Nuevo reporte").
//! - De `perfiles` y `miembros` se piden solo las columnas que se muestran (antes `select *` exponía datos de más), y los
//!   autores se resuelven con mapas en vez de búsquedas lineales.
//! - Las respuestas rápidas piden confirmación antes de publicarse.
//! - Crear un reporte no recarga toda la vista (se reemplaza la URL sin navegar).
//! - Si aparece un autor nuevo por tiempo real, se vuelven a leer los nombres.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::{Deserialize, Serialize};
use serde_json::json;
use wasm_bindgen::{JsCast, JsValue};

use crate::estado::{app, Ruta};
use crate::modelos::{Miembro, Perfil};
use crate::sb::rest::de;
use crate::sb::Error;
use crate::ui::{abrir_modal, aviso, aviso_error, cerrar_modal_id, confirmar, fallo, hay_modal, valor, Vacio};
use crate::util::{esc, hace_cuanto, para_buscar, parse_ts, storage_get, storage_set, ts_es};

const FIRMAS_FORO: [(&str, &str); 2] = [("comandancia", "Comandancia 21st"), ("admin", "Administrador Web")];
const RESPUESTAS_FORO: [&str; 3] = ["Solucionado ✅", "Rechazado ❌", "En progreso 🕛"];
const CLAVE_FIRMA_FORO: &str = "panel21.foroFirma";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Cuenta {
    count: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Tema {
    id: i64,
    titulo: String,
    texto: String,
    autor: String,
    fijado: bool,
    creado_en: String,
    editado_en: Option<String>,
    ultima_actividad: String,
    #[serde(skip_serializing)]
    foro_comentarios: Vec<Cuenta>,
    /// No es columna: cantidad de comentarios.
    #[serde(skip)]
    n: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Comentario {
    id: i64,
    tema_id: i64,
    texto: String,
    autor: String,
    creado_en: String,
    editado_en: Option<String>,
    firma: Option<String>,
}

/// Nombres y fotos de los autores (por id de perfil).
#[derive(Clone, Debug, Default, PartialEq)]
struct Autores {
    nombres: HashMap<String, String>,
    fotos: HashMap<String, String>,
}

impl Autores {
    fn nombre(&self, uid: &str) -> String {
        self.nombres.get(uid).cloned().unwrap_or_else(|| "Cuenta borrada".into())
    }
    fn inicial(&self, uid: &str) -> String {
        let n = self.nombre(uid);
        // Sin el rango del principio ("SGT Rex" → "R").
        let sin_rango = match n.split_once(char::is_whitespace) {
            Some((a, b)) if !a.is_empty() && a.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) => b.to_string(),
            _ => n,
        };
        sin_rango.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into())
    }
}

fn nombre_firma(f: Option<&str>) -> Option<&'static str> {
    FIRMAS_FORO.iter().find(|(k, _)| Some(*k) == f).map(|(_, n)| *n)
}

async fn listar_temas() -> Result<Vec<Tema>, Error> {
    let mut l: Vec<Tema> = de("foro_temas").select("*,foro_comentarios(count)").order("id", true).todos().await?;
    for t in &mut l {
        t.n = t.foro_comentarios.first().map(|c| c.count).unwrap_or(0);
        t.foro_comentarios.clear();
    }
    Ok(l)
}

async fn listar_comentarios(tema: i64) -> Result<Vec<Comentario>, Error> {
    de("foro_comentarios").select("*").eq("tema_id", tema).order("creado_en", true).order("id", true).todos().await
}

async fn cargar_autores() -> Result<Autores, Error> {
    let (p, m) = futures::join!(
        de("perfiles_publicos").select("id,nombre,miembro_id,discord_avatar").order("id", true).todos::<Perfil>(),
        de("miembros").select("id,nombre,grado").order("id", true).todos::<Miembro>()
    );
    let (p, m) = (p?, m?);
    let por_id: HashMap<i64, Miembro> = m.into_iter().map(|m| (m.id, m)).collect();
    let mut a = Autores::default();
    for x in p {
        let nombre = x.miembro_id.and_then(|id| por_id.get(&id)).map(|m| format!("{} {}", m.grado(), m.nombre)).unwrap_or_else(|| x.nombre.clone());
        if let Some(f) = x.avatar_seguro() {
            a.fotos.insert(x.id.clone(), f);
        }
        a.nombres.insert(x.id, nombre);
    }
    Ok(a)
}

fn ordenar(l: &mut [Tema]) {
    let ms = |t: &Tema| parse_ts(&t.ultima_actividad).map(|d| d.timestamp_millis()).unwrap_or(0);
    l.sort_by(|a, b| b.fijado.cmp(&a.fijado).then_with(|| ms(b).cmp(&ms(a))));
}

/// `21/12/26, 14:05` (hora de España).
fn fecha_hora(ts: &str) -> String {
    ts_es(ts).map(|d| d.format("%d/%m/%y, %H:%M").to_string()).unwrap_or_default()
}

/// Texto escapado con saltos de línea (CSS pre-wrap) y links clickeables.
fn texto_foro(t: &str) -> String {
    let e = esc(t);
    let mut out = String::with_capacity(e.len());
    let mut resto = e.as_str();
    loop {
        let pos = [resto.find("https://"), resto.find("http://")].into_iter().flatten().min();
        let Some(p) = pos else {
            out.push_str(resto);
            break;
        };
        out.push_str(&resto[..p]);
        let r = &resto[p..];
        let fin = r.find(|c: char| c.is_whitespace() || c == '<').unwrap_or(r.len());
        let u = &r[..fin];
        let esquema = if u.starts_with("https://") { 8 } else { 7 };
        if u.len() > esquema {
            out.push_str(&format!(r#"<a href="{u}" target="_blank" rel="noopener noreferrer">{u}</a>"#));
        } else {
            out.push_str(u);
        }
        resto = &r[fin..];
    }
    out
}

fn reemplazar_hash(h: &str) {
    if let Ok(hist) = crate::util::window().history() {
        let _ = hist.replace_state_with_url(&JsValue::NULL, "", Some(h));
    }
}

fn desplazar(el: &web_sys::Element) {
    let op = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&op, &"behavior".into(), &"smooth".into());
    let _ = js_sys::Reflect::set(&op, &"block".into(), &"nearest".into());
    if let Ok(f) = js_sys::Reflect::get(el, &"scrollIntoView".into()) {
        if let Ok(f) = f.dyn_into::<js_sys::Function>() {
            let _ = f.call1(el, &op);
        }
    }
}

fn enfocar_selector(sel: &'static str) {
    request_animation_frame(move || {
        if let Some(el) = crate::util::window().document().and_then(|d| d.query_selector(sel).ok().flatten()) {
            if let Ok(h) = el.dyn_into::<web_sys::HtmlElement>() {
                let _ = h.focus();
            }
        }
    });
}

// ------------------------------------------------------------------ estado

#[derive(Clone, Copy)]
struct Ctx {
    temas: RwSignal<Vec<Tema>>,
    autores: RwSignal<Arc<Autores>>,
    actual: RwSignal<Option<i64>>,
    comentarios: RwSignal<Vec<Comentario>>,
    cargando_tema: RwSignal<bool>,
    editando: RwSignal<Option<i64>>,
    texto_edit: RwSignal<String>,
    respuesta: RwSignal<String>,
    firma: RwSignal<String>,
    enviando: RwSignal<bool>,
    pedido: StoredValue<u64>,
}

impl Ctx {
    fn tema(&self, id: i64) -> Option<Tema> {
        self.temas.with_untracked(|l| l.iter().find(|t| t.id == id).cloned())
    }
}

fn abrir_tema(c: Ctx, id: Option<i64>) {
    c.actual.set(id);
    c.editando.set(None);
    c.respuesta.set(String::new());
    c.comentarios.set(vec![]);
    let n = c.pedido.get_value() + 1;
    c.pedido.set_value(n);
    let Some(id) = id.filter(|id| c.tema(*id).is_some()) else {
        c.cargando_tema.set(false);
        return;
    };
    c.cargando_tema.set(true);
    spawn_local(async move {
        let r = listar_comentarios(id).await;
        if c.pedido.try_get_value() != Some(n) {
            return;
        }
        match r {
            Ok(l) => {
                c.comentarios.try_set(l);
            }
            Err(e) => fallo(&e),
        }
        c.cargando_tema.try_set(false);
    });
}

/// Cambios de otras cuentas en tiempo real (no se repinta si hay un modal o una edición en curso).
fn refrescar(c: Ctx) {
    if hay_modal() || c.editando.get_untracked().is_some() || !c.respuesta.get_untracked().trim().is_empty() {
        return;
    }
    spawn_local(async move {
        let Ok(mut l) = listar_temas().await else { return };
        ordenar(&mut l);
        let falta_autor = c.autores.with_untracked(|a| l.iter().any(|t| !a.nombres.contains_key(&t.autor)));
        if falta_autor {
            if let Ok(a) = cargar_autores().await {
                c.autores.try_set(Arc::new(a));
            }
        }
        let actual = c.actual.get_untracked();
        let sigue = actual.map(|id| l.iter().any(|t| t.id == id)).unwrap_or(false);
        if c.temas.try_set(l).is_some() {
            return;
        }
        match actual {
            Some(id) if sigue => {
                if let Ok(cs) = listar_comentarios(id).await {
                    if c.actual.try_get_untracked() == Some(Some(id)) && c.editando.try_get_untracked() == Some(None) {
                        c.comentarios.try_set(cs);
                    }
                }
            }
            Some(_) => abrir_tema(c, None),
            None => {}
        }
    });
}

async fn enviar_comentario(c: Ctx, texto: String, rapida: bool) {
    let texto = texto.trim().to_string();
    if texto.is_empty() {
        aviso_error("Escribí un comentario o elegí una respuesta rápida.");
        return;
    }
    let Some(tema) = c.actual.get_untracked() else { return };
    if rapida && !confirmar("Respuesta rápida", &format!("¿Publicar \"{texto}\" en este reporte?"), "Publicar").await {
        return;
    }
    if c.enviando.get_untracked() {
        return;
    }
    c.enviando.set(true);
    let firma = c.firma.get_untracked();
    let cuerpo = json!({ "tema_id": tema, "texto": texto, "firma": if firma.is_empty() { serde_json::Value::Null } else { firma.into() } });
    let r: Result<Vec<Comentario>, Error> = de("foro_comentarios").insert(&cuerpo).await;
    match r.and_then(|mut v| v.pop().ok_or_else(|| Error::nuevo("No tenés permiso para hacer esto."))) {
        Ok(g) => {
            if c.actual.try_get_untracked() == Some(Some(tema)) {
                c.comentarios.try_update(|l| l.push(g));
                if !rapida {
                    c.respuesta.try_set(String::new());
                }
            }
            let n = c.comentarios.try_with_untracked(|l| l.len() as i64).unwrap_or(0);
            let ahora = crate::util::ahora_utc().to_rfc3339();
            c.temas.try_update(|l| {
                if let Some(t) = l.iter_mut().find(|t| t.id == tema) {
                    t.n = n;
                    t.ultima_actividad = ahora;
                }
                ordenar(l);
            });
            request_animation_frame(|| {
                if let Some(el) = crate::util::window().document().and_then(|d| d.query_selector(".foro-comentarios .foro-com:last-child").ok().flatten()) {
                    desplazar(&el);
                }
            });
        }
        Err(e) => fallo(&e),
    }
    c.enviando.try_set(false);
}

// ------------------------------------------------------------------ vista

#[derive(Clone, Copy, PartialEq)]
enum EstadoPanel {
    Vacio(bool),
    Cargando,
    Tema(i64),
}

#[component]
pub fn Foro(ruta: Ruta) -> impl IntoView {
    let pedido_tema = ruta.param("tema").and_then(|t| t.parse::<i64>().ok());
    let firma_guardada = storage_get(CLAVE_FIRMA_FORO).filter(|f| FIRMAS_FORO.iter().any(|(k, _)| k == f)).unwrap_or_default();
    let c = Ctx {
        temas: RwSignal::new(vec![]),
        autores: RwSignal::new(Arc::new(Autores::default())),
        actual: RwSignal::new(None),
        comentarios: RwSignal::new(vec![]),
        cargando_tema: RwSignal::new(false),
        editando: RwSignal::new(None),
        texto_edit: RwSignal::new(String::new()),
        respuesta: RwSignal::new(String::new()),
        firma: RwSignal::new(firma_guardada),
        enviando: RwSignal::new(false),
        pedido: StoredValue::new(0),
    };
    let listo = RwSignal::new(false);
    let busqueda = RwSignal::new(String::new());

    spawn_local(async move {
        let (t, a) = futures::join!(listar_temas(), cargar_autores());
        match (t, a) {
            (Ok(mut t), Ok(a)) => {
                ordenar(&mut t);
                let abrir = pedido_tema.filter(|id| t.iter().any(|x| x.id == *id)).or_else(|| t.first().map(|x| x.id));
                c.autores.try_set(Arc::new(a));
                if c.temas.try_set(t).is_none() {
                    listo.set(true);
                    abrir_tema(c, abrir);
                }
            }
            (Err(e), _) | (_, Err(e)) => fallo(&e),
        }
    });
    crate::sb::realtime::suscribir_vista(&["foro_temas", "foro_comentarios"], move || refrescar(c));

    let lista = move || {
        let q = para_buscar(busqueda.get().trim());
        let a = c.autores.get();
        let actual = c.actual.get();
        c.temas.with(|todos| {
            let l: Vec<&Tema> = todos
                .iter()
                .filter(|t| q.is_empty() || para_buscar(&format!("{} {} {}", t.titulo, t.texto, a.nombre(&t.autor))).contains(&q))
                .collect();
            if l.is_empty() {
                let v = if todos.is_empty() {
                    view! { "Todavía no hay reportes."<br/>"Creá el primero con "<strong>"+ Nuevo reporte"</strong>"." }.into_any()
                } else {
                    view! { "Ningún reporte coincide." }.into_any()
                };
                return view! { <div class="vacio" style="padding:24px 12px">{v}</div> }.into_any();
            }
            l.into_iter()
                .map(|t| {
                    let id = t.id;
                    view! {
                        <a class="foro-item" class:activo=actual == Some(id) href=format!("#/foro?tema={id}")
                            on:click=move |ev| { ev.prevent_default(); reemplazar_hash(&format!("#/foro?tema={id}")); abrir_tema(c, Some(id)); }>
                            <div class="foro-item-titulo">
                                {t.fijado.then(|| view! { <span class="foro-pin" title="Fijado">"📌"</span> })}{t.titulo.clone()}
                            </div>
                            <div class="foro-item-meta">{format!("{} · {}", a.nombre(&t.autor), hace_cuanto(&t.ultima_actividad))}
                                <span class="foro-cuenta" title="Comentarios">{format!("💬 {}", t.n)}</span>
                            </div>
                        </a>
                    }
                })
                .collect_view()
                .into_any()
        })
    };

    let estado = Memo::new(move |_| {
        let id = c.actual.get();
        let hay = c.temas.with(|l| !l.is_empty());
        match id {
            Some(id) if c.temas.with(|l| l.iter().any(|t| t.id == id)) => {
                if c.cargando_tema.get() {
                    EstadoPanel::Cargando
                } else {
                    EstadoPanel::Tema(id)
                }
            }
            _ => EstadoPanel::Vacio(hay),
        }
    });
    let panel = move || match estado.get() {
        EstadoPanel::Vacio(hay) => {
            let t = if hay { "Elegí un reporte de la lista para leerlo." } else { "Acá vas a ver los reportes y sus comentarios." };
            view! { <div class="vacio">{t}</div> }.into_any()
        }
        EstadoPanel::Cargando => view! { <Vacio texto="Cargando…"/> }.into_any(),
        EstadoPanel::Tema(id) => view! { <PanelTema c=c id=id/> }.into_any(),
    };

    view! {
        <Show when=move || listo.get() fallback=|| view! { <Vacio texto="Cargando…"/> }>
            <div class="foro">
                <aside class="foro-lista">
                    <div class="foro-lista-cab">
                        <input class="entrada" id="foro-buscar" placeholder="Buscar reporte…" prop:value=move || busqueda.get()
                            on:input=move |ev| busqueda.set(valor(&ev))/>
                        <button class="btn primario" id="foro-nuevo" on:click=move |_| formulario_tema(c, None)>"+ Nuevo reporte"</button>
                    </div>
                    <div id="foro-temas">{lista}</div>
                </aside>
                <section class="foro-tema tarjeta" id="foro-tema">{panel}</section>
            </div>
            <p class="ayuda">"Contá acá cualquier error o cosa rara que encuentres en el panel: qué hiciste, qué esperabas y qué pasó. Lo leen todas las cuentas. "
                <kbd>"Ctrl"</kbd>"+"<kbd>"Enter"</kbd>" publica el comentario."</p>
        </Show>
    }
}

#[component]
fn PanelTema(c: Ctx, id: i64) -> impl IntoView {
    let a = app();
    let yo = a.mi_perfil_id();
    let admin = a.es_admin();
    let tema = Memo::new(move |_| c.temas.with(|l| l.iter().find(|t| t.id == id).cloned()));

    let fijar = move |_| {
        let Some(t) = c.tema(id) else { return };
        spawn_local(async move {
            let r: Result<Vec<Tema>, Error> = de("foro_temas").eq("id", t.id).update(&json!({ "fijado": !t.fijado })).await;
            match r.and_then(|mut v| v.pop().ok_or_else(|| Error::nuevo("No tenés permiso para hacer esto."))) {
                Ok(g) => {
                    c.temas.try_update(|l| {
                        if let Some(x) = l.iter_mut().find(|x| x.id == g.id) {
                            x.fijado = g.fijado;
                        }
                        ordenar(l);
                    });
                }
                Err(e) => fallo(&e),
            }
        });
    };
    let borrar = move |_| {
        let Some(t) = c.tema(id) else { return };
        let n = c.comentarios.with_untracked(|l| l.len());
        spawn_local(async move {
            let msj = format!("¿Borrar \"{}\" con sus {n} comentario{}? No se puede deshacer.", t.titulo, if n == 1 { "" } else { "s" });
            if !confirmar("Borrar reporte", &msj, "Borrar").await {
                return;
            }
            match de("foro_temas").eq("id", t.id).delete().await {
                Ok(()) => {
                    c.temas.try_update(|l| l.retain(|x| x.id != t.id));
                    reemplazar_hash("#/foro");
                    if c.actual.try_get_untracked() == Some(Some(t.id)) {
                        abrir_tema(c, None);
                    }
                    aviso("Reporte borrado.");
                }
                Err(e) => fallo(&e),
            }
        });
    };

    let yo_c = yo.clone();
    let cabecera = move || {
        let t = tema.get()?;
        let mio = t.autor == yo_c;
        let autor = c.autores.with(|a| a.nombre(&t.autor));
        let editado = if t.editado_en.as_deref().map(|x| !x.is_empty()).unwrap_or(false) { " · editado" } else { "" };
        let t2 = t.clone();
        Some(view! {
            <header class="foro-tema-cab">
                <div style="min-width:0">
                    <h2>{if t.fijado { "📌 " } else { "" }}{t.titulo.clone()}</h2>
                    <div class="foro-item-meta">"Por "<strong>{autor}</strong>{format!(" · {}{}", fecha_hora(&t.creado_en), editado)}</div>
                </div>
                <div class="foro-acciones">
                    {admin.then(|| view! { <button class="btn chico" on:click=fijar>{if t.fijado { "Desfijar" } else { "Fijar" }}</button> })}
                    {mio.then(move || view! { <button class="btn chico" on:click=move |_| formulario_tema(c, Some(t2.clone()))>"Editar"</button> })}
                    {(mio || admin).then(|| view! { <button class="btn chico peligro" on:click=borrar>"Borrar"</button> })}
                </div>
            </header>
            {(!t.texto.is_empty()).then(|| view! { <div class="foro-texto" inner_html=texto_foro(&t.texto)></div> })}
        })
    };

    let yo_l = yo.clone();
    let comentarios = move || {
        let a = c.autores.get();
        let editando = c.editando.get();
        let l = c.comentarios.get();
        let n = l.len();
        let cuerpo = if l.is_empty() {
            view! { <div class="tenue" style="padding:6px 0 4px">"Sin comentarios todavía."</div> }.into_any()
        } else {
            l.into_iter()
                .map(|cm| {
                    let cid = cm.id;
                    let firma = nombre_firma(cm.firma.as_deref());
                    let avatar = if firma.is_some() {
                        view! { <div class="foro-avatar con-foto"><img src="img/logo-21.png" alt=""/></div> }.into_any()
                    } else if let Some(f) = a.fotos.get(&cm.autor) {
                        view! { <div class="foro-avatar con-foto"><img src=f.clone() alt=""/></div> }.into_any()
                    } else {
                        view! { <div class="foro-avatar">{a.inicial(&cm.autor)}</div> }.into_any()
                    };
                    let nombre = firma.map(String::from).unwrap_or_else(|| a.nombre(&cm.autor));
                    let mio = cm.autor == yo_l;
                    let editado = if cm.editado_en.as_deref().map(|x| !x.is_empty()).unwrap_or(false) { " · editado" } else { "" };
                    let texto_orig = cm.texto.clone();
                    let contenido = if editando == Some(cid) {
                        view! {
                            <div class="foro-texto">
                                <textarea class="entrada" style="min-height:80px;width:100%" prop:value=move || c.texto_edit.get()
                                    on:input=move |ev| c.texto_edit.set(valor(&ev))></textarea>
                                <div style="display:flex;gap:6px;justify-content:flex-end;margin-top:6px">
                                    <button class="btn chico" on:click=move |_| c.editando.set(None)>"Cancelar"</button>
                                    <button class="btn chico primario" on:click=move |_| guardar_comentario(c, cid)>"Guardar"</button>
                                </div>
                            </div>
                        }
                        .into_any()
                    } else {
                        view! { <div class="foro-texto" inner_html=texto_foro(&cm.texto)></div> }.into_any()
                    };
                    view! {
                        <article class="foro-com">
                            {avatar}
                            <div class="foro-com-cuerpo">
                                <div class="foro-com-cab"><strong>{nombre}</strong>
                                    <span class="tenue" title=fecha_hora(&cm.creado_en)>{format!("{}{}", hace_cuanto(&cm.creado_en), editado)}</span>
                                    <span class="espacio"></span>
                                    {mio.then(move || view! {
                                        <button class="btn-link" on:click=move |_| {
                                            c.texto_edit.set(texto_orig.clone());
                                            c.editando.set(Some(cid));
                                            enfocar_selector(".foro-com textarea");
                                        }>"Editar"</button>
                                    })}
                                    {(mio || admin).then(|| view! { <button class="btn-link peligro" on:click=move |_| borrar_comentario(c, cid)>"Borrar"</button> })}
                                </div>
                                {contenido}
                            </div>
                        </article>
                    }
                })
                .collect_view()
                .into_any()
        };
        view! {
            <h3 class="foro-sub">"Comentarios "<span>{n}</span></h3>
            <div class="foro-comentarios">{cuerpo}</div>
        }
    };

    let responder = if admin {
        let mi_nombre = c.autores.with_untracked(|a| a.nombre(&yo));
        let rapidas = RESPUESTAS_FORO
            .iter()
            .map(|r| {
                let r = *r;
                view! { <button type="button" class="btn chico" disabled=move || c.enviando.get()
                    on:click=move |_| spawn_local(enviar_comentario(c, r.to_string(), true))>{r}</button> }
            })
            .collect_view();
        let firmas = FIRMAS_FORO
            .iter()
            .map(|(k, n)| {
                let k = *k;
                view! { <option value=k prop:selected=move || c.firma.get() == k>{*n}</option> }
            })
            .collect_view();
        view! {
            <form class="foro-responder" id="foro-responder" on:submit=move |ev| { ev.prevent_default(); spawn_local(enviar_comentario(c, c.respuesta.get_untracked(), false)); }>
                <div class="foro-rapidas"><span class="tenue">"Respuesta rápida:"</span>{rapidas}</div>
                <textarea name="texto" maxlength="5000" placeholder="O escribí un comentario…" prop:value=move || c.respuesta.get()
                    on:input=move |ev| c.respuesta.set(valor(&ev))
                    on:keydown=move |ev| if ev.key() == "Enter" && (ev.ctrl_key() || ev.meta_key()) {
                        ev.prevent_default();
                        spawn_local(enviar_comentario(c, c.respuesta.get_untracked(), false));
                    }></textarea>
                <div class="foro-responder-pie">
                    <label class="foro-firma"><span class="tenue">"Responder como"</span>
                        <select name="firma" class="entrada" on:change=move |ev| { let v = valor(&ev); storage_set(CLAVE_FIRMA_FORO, &v); c.firma.set(v); }>
                            <option value="" prop:selected=move || c.firma.get().is_empty()>{mi_nombre}</option>
                            {firmas}
                        </select>
                    </label>
                    <button class="btn primario" disabled=move || c.enviando.get()>"Comentar"</button>
                </div>
            </form>
        }
        .into_any()
    } else {
        view! { <p class="tenue" style="margin:10px 0 0">"Solo el Administrador Web responde los reportes."</p> }.into_any()
    };

    view! {
        {cabecera}
        {comentarios}
        {responder}
    }
}

fn guardar_comentario(c: Ctx, id: i64) {
    let texto = c.texto_edit.get_untracked().trim().to_string();
    if texto.is_empty() {
        return;
    }
    spawn_local(async move {
        let cuerpo = json!({ "texto": texto, "editado_en": crate::util::ahora_utc().to_rfc3339() });
        let r: Result<Vec<Comentario>, Error> = de("foro_comentarios").eq("id", id).update(&cuerpo).await;
        match r.and_then(|mut v| v.pop().ok_or_else(|| Error::nuevo("No tenés permiso para hacer esto."))) {
            Ok(g) => {
                c.comentarios.try_update(|l| {
                    if let Some(x) = l.iter_mut().find(|x| x.id == g.id) {
                        *x = g;
                    }
                });
                c.editando.try_set(None);
            }
            Err(e) => fallo(&e),
        }
    });
}

fn borrar_comentario(c: Ctx, id: i64) {
    spawn_local(async move {
        if !confirmar("Borrar comentario", "¿Borrar este comentario? No se puede deshacer.", "Borrar").await {
            return;
        }
        match de("foro_comentarios").eq("id", id).delete().await {
            Ok(()) => {
                c.comentarios.try_update(|l| l.retain(|x| x.id != id));
                let n = c.comentarios.try_with_untracked(|l| l.len() as i64).unwrap_or(0);
                if let Some(t) = c.actual.try_get_untracked().flatten() {
                    c.temas.try_update(|l| {
                        if let Some(x) = l.iter_mut().find(|x| x.id == t) {
                            x.n = n;
                        }
                    });
                }
            }
            Err(e) => fallo(&e),
        }
    });
}

fn formulario_tema(c: Ctx, t: Option<Tema>) {
    let titulo = if t.is_some() { "Editar reporte" } else { "Nuevo reporte de bug" };
    let mid = Arc::new(AtomicU64::new(0));
    let m2 = mid.clone();
    let id = abrir_modal(titulo, "", move || view! { <FormTema c=c t=t.clone() mid=m2.clone()/> }.into_any());
    mid.store(id, Ordering::Relaxed);
}

#[component]
fn FormTema(c: Ctx, t: Option<Tema>, mid: Arc<AtomicU64>) -> impl IntoView {
    let titulo = RwSignal::new(t.as_ref().map(|t| t.titulo.clone()).unwrap_or_default());
    let texto = RwSignal::new(t.as_ref().map(|t| t.texto.clone()).unwrap_or_default());
    let guardando = RwSignal::new(false);
    let editar = t.as_ref().map(|t| t.id);
    let mid_c = mid.clone();
    let enviar = move |ev: web_sys::SubmitEvent| {
        ev.prevent_default();
        if guardando.get_untracked() {
            return;
        }
        let ti = titulo.get_untracked().trim().to_string();
        if ti.is_empty() {
            aviso_error("Poné el título.");
            return;
        }
        let cuerpo = json!({ "titulo": ti, "texto": texto.get_untracked().trim() });
        let mid = mid.clone();
        guardando.set(true);
        spawn_local(async move {
            let r: Result<Vec<Tema>, Error> = match editar {
                Some(id) => de("foro_temas").eq("id", id).update(&cuerpo).await,
                None => de("foro_temas").insert(&cuerpo).await,
            };
            match r.and_then(|mut v| v.pop().ok_or_else(|| Error::nuevo("No tenés permiso para hacer esto."))) {
                Ok(mut g) => {
                    let gid = g.id;
                    c.temas.try_update(|l| {
                        match l.iter_mut().find(|x| x.id == gid) {
                            Some(x) => {
                                g.n = x.n;
                                *x = g;
                            }
                            None => l.push(g),
                        }
                        ordenar(l);
                    });
                    cerrar_modal_id(mid.load(Ordering::Relaxed));
                    aviso(if editar.is_some() { "Reporte guardado." } else { "Reporte publicado." });
                    reemplazar_hash(&format!("#/foro?tema={gid}"));
                    if editar.is_none() || c.actual.get_untracked() != Some(gid) {
                        abrir_tema(c, Some(gid));
                    }
                }
                Err(e) => {
                    fallo(&e);
                    guardando.try_set(false);
                }
            }
        });
    };
    view! {
        <form id="form-tema" on:submit=enviar>
            <label class="campo"><span>"Título"</span>
                <input name="titulo" required maxlength="120" placeholder="Ej: No se guarda la hora en el calendario"
                    prop:value=move || titulo.get() on:input=move |ev| titulo.set(valor(&ev))/>
            </label>
            <label class="campo"><span>"Detalle "<small class="tenue">"(qué hiciste, qué esperabas y qué pasó)"</small></span>
                <textarea name="texto" maxlength="5000" style="min-height:140px" prop:value=move || texto.get() on:input=move |ev| texto.set(valor(&ev))></textarea>
            </label>
            <div class="modal-pie">
                <button type="button" class="btn" on:click=move |_| cerrar_modal_id(mid_c.load(Ordering::Relaxed))>"Cancelar"</button>
                <button class="btn primario" disabled=move || guardando.get()>{if editar.is_some() { "Guardar" } else { "Publicar reporte" }}</button>
            </div>
        </form>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links() {
        assert_eq!(texto_foro("ver https://a.com/x?y=1&z <b>"), "ver <a href=\"https://a.com/x?y=1&amp;z\" target=\"_blank\" rel=\"noopener noreferrer\">https://a.com/x?y=1&amp;z</a> &lt;b&gt;");
        assert_eq!(texto_foro("http://"), "http://");
    }
}
