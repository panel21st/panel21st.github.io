//! Cliente mínimo de Supabase escrito en Rust (reemplaza a supabase-js).
//! - `rest`: PostgREST (tablas y RPC), con paginado automático para no perder filas pasado el tope de 1000.
//! - `auth`: GoTrue con Discord OAuth (flujo PKCE), refresco de sesión y cierre de sesión.
//! - `realtime`: un solo WebSocket (Phoenix) para todos los cambios de tablas, con reconexión.
//! - `storage`: subir y borrar fotos del bucket de anuncios.

pub mod auth;
pub mod realtime;
pub mod rest;
pub mod storage;

use std::cell::RefCell;
use std::fmt;

use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

#[derive(Clone, Debug, serde::Deserialize)]
pub struct Config {
    pub supabase_url: String,
    pub supabase_anon_key: String,
}

thread_local! {
    static CONFIG: RefCell<Option<Config>> = const { RefCell::new(None) };
}

pub fn config() -> Config {
    CONFIG.with(|c| c.borrow().clone()).unwrap_or(Config { supabase_url: String::new(), supabase_anon_key: String::new() })
}

pub fn url_base() -> String {
    config().supabase_url.trim_end_matches('/').to_string()
}

pub fn anon_key() -> String {
    config().supabase_anon_key
}

/// true si `config.json` tiene una URL y una clave de Supabase reales.
pub fn configurado() -> bool {
    let c = config();
    // http solo se acepta para el entorno local de pruebas (dev/).
    let local = c.supabase_url.starts_with("http://127.0.0.1:") || c.supabase_url.starts_with("http://localhost:");
    (c.supabase_url.starts_with("https://") || local) && !c.supabase_url.contains("TU-PROYECTO") && c.supabase_anon_key.len() > 20
}

/// Lee `config.json` (al lado de index.html). Se puede cambiar sin recompilar.
pub async fn cargar_config() -> Result<(), Error> {
    // En localhost se usa `local/config.json` si existe (entorno de pruebas de dev/); si no, el config.json normal.
    let host = crate::util::window().location().hostname().unwrap_or_default();
    let mut r = None;
    if host == "localhost" || host == "127.0.0.1" {
        r = http("GET", "local/config.json?v=1", &[], None).await.ok().filter(|r| r.status < 400);
    }
    let r = match r {
        Some(r) => r,
        None => http("GET", "config.json?v=1", &[], None).await?,
    };
    if r.status >= 400 {
        return Err(Error::nuevo("No se encontró config.json junto al panel."));
    }
    let c: Config = serde_json::from_str(&r.texto).map_err(|e| Error::nuevo(format!("config.json inválido: {e}")))?;
    CONFIG.with(|x| *x.borrow_mut() = Some(c));
    Ok(())
}

// ------------------------------------------------------------------ errores

/// Error ya traducido al texto que ve el usuario.
#[derive(Clone, Debug, PartialEq)]
pub struct Error {
    pub mensaje: String,
    pub status: u16,
}

impl Error {
    pub fn nuevo(m: impl Into<String>) -> Self {
        Error { mensaje: m.into(), status: 0 }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.mensaje)
    }
}

impl From<JsValue> for Error {
    fn from(v: JsValue) -> Self {
        let m = v.as_string().or_else(|| js_sys::Reflect::get(&v, &"message".into()).ok().and_then(|x| x.as_string()));
        Error::nuevo(match m {
            Some(m) if m.to_lowercase().contains("fetch") => "No se pudo conectar con el servidor. Revisá tu conexión.".to_string(),
            Some(m) => m,
            None => "Error desconocido.".to_string(),
        })
    }
}

/// Mapeo de mensajes del servidor a textos para el usuario (`traducirError` del original).
pub fn traducir(m: &str) -> String {
    let l = m.to_lowercase();
    if l.contains("row-level security") {
        return "No tenés permiso para hacer esto.".into();
    }
    if l.contains("bloqueada") && !l.contains("herramientas_bloqueadas") && l.contains("celda") {
        return "La celda está bloqueada.".into();
    }
    if l.contains("miembros_iconico_unico") {
        return "Ese nombre icónico ya lo tiene otro miembro.".into();
    }
    if l.contains("perfiles_miembro_unico") {
        return "Ese miembro ya está vinculado a otra cuenta.".into();
    }
    if l.contains("actividades_link_unico") {
        return "Ese informe ya está registrado en otra actividad.".into();
    }
    if l.contains("perfiles_discord_id_unico") {
        return "Ese Discord ya está vinculado a otra cuenta del panel.".into();
    }
    if l.contains("jwt expired") {
        return "Tu sesión venció. Volvé a entrar con Discord.".into();
    }
    m.to_string()
}

/// Extrae el mensaje de una respuesta de error de PostgREST / GoTrue / Storage.
fn mensaje_de_error(texto: &str, status: u16) -> String {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(texto) {
        for k in ["message", "msg", "error_description", "error"] {
            if let Some(s) = v.get(k).and_then(|x| x.as_str()) {
                if !s.is_empty() {
                    return traducir(s);
                }
            }
        }
    }
    if texto.trim().is_empty() {
        format!("Error del servidor ({status}).")
    } else {
        traducir(texto)
    }
}

// ------------------------------------------------------------------ HTTP

pub enum Cuerpo {
    Texto(String),
    Blob(web_sys::Blob),
}

pub struct Resp {
    pub status: u16,
    pub texto: String,
    pub headers: web_sys::Headers,
}

impl Resp {
    pub fn header(&self, k: &str) -> Option<String> {
        self.headers.get(k).ok().flatten()
    }
    /// Convierte las respuestas 4xx/5xx en `Error` con el texto ya traducido.
    pub fn ok(self) -> Result<Resp, Error> {
        if self.status >= 400 {
            Err(Error { mensaje: mensaje_de_error(&self.texto, self.status), status: self.status })
        } else {
            Ok(self)
        }
    }
}

pub async fn http(metodo: &str, url: &str, headers: &[(&str, String)], cuerpo: Option<Cuerpo>) -> Result<Resp, Error> {
    let init = web_sys::RequestInit::new();
    init.set_method(metodo);
    let h = web_sys::Headers::new()?;
    for (k, v) in headers {
        h.set(k, v)?;
    }
    init.set_headers(&h);
    match cuerpo {
        Some(Cuerpo::Texto(t)) => init.set_body(&JsValue::from_str(&t)),
        Some(Cuerpo::Blob(b)) => init.set_body(&b),
        None => {}
    }
    let req = web_sys::Request::new_with_str_and_init(url, &init)?;
    let w = web_sys::window().ok_or_else(|| Error::nuevo("sin ventana"))?;
    let resp: web_sys::Response = JsFuture::from(w.fetch_with_request(&req)).await?.dyn_into()?;
    let texto = JsFuture::from(resp.text()?).await?.as_string().unwrap_or_default();
    Ok(Resp { status: resp.status(), texto, headers: resp.headers() })
}

/// Headers comunes de Supabase con el token de la sesión (o la clave anon si no hay sesión).
pub async fn headers_supabase() -> Vec<(&'static str, String)> {
    let token = auth::token().await;
    vec![("apikey", anon_key()), ("Authorization", format!("Bearer {token}"))]
}

pub fn encode(s: &str) -> String {
    js_sys::encode_uri_component(s).as_string().unwrap_or_default()
}
