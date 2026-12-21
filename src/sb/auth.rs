//! Supabase Auth (GoTrue): login con Discord por OAuth con PKCE, refresco y cierre de sesión.

use std::cell::{Cell, RefCell};

use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{anon_key, encode, http, url_base, Cuerpo, Error};

const CLAVE_SESION: &str = "panel21.sesion";
const CLAVE_PKCE: &str = "panel21.pkce";
/// Scopes de Discord y `prompt=none` (si ya autorizó, no vuelve a preguntar), igual que el original.
const SCOPES: &str = "identify email";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sesion {
    pub access_token: String,
    pub refresh_token: String,
    /// Segundos epoch en que vence el access token.
    pub expires_at: f64,
    #[serde(default)]
    pub user: serde_json::Value,
}

impl Sesion {
    pub fn usuario_id(&self) -> String {
        self.user.get("id").and_then(|v| v.as_str()).unwrap_or_default().to_string()
    }
    /// ¿La identidad Discord está vinculada a la cuenta de Auth?
    pub fn tiene_discord(&self) -> bool {
        self.user
            .get("identities")
            .and_then(|v| v.as_array())
            .map(|ids| ids.iter().any(|i| i.get("provider").and_then(|p| p.as_str()) == Some("discord")))
            .unwrap_or(false)
    }
}

#[derive(Deserialize)]
struct RespSesion {
    access_token: String,
    refresh_token: String,
    #[serde(default)]
    expires_at: Option<f64>,
    #[serde(default)]
    expires_in: Option<f64>,
    #[serde(default)]
    user: serde_json::Value,
}

impl From<RespSesion> for Sesion {
    fn from(r: RespSesion) -> Self {
        let ahora = js_sys::Date::now() / 1000.0;
        Sesion {
            access_token: r.access_token,
            refresh_token: r.refresh_token,
            expires_at: r.expires_at.unwrap_or(ahora + r.expires_in.unwrap_or(3600.0)),
            user: r.user,
        }
    }
}

thread_local! {
    static SESION: RefCell<Option<Sesion>> = const { RefCell::new(None) };
    static REFRESCANDO: Cell<bool> = const { Cell::new(false) };
}

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

pub fn sesion() -> Option<Sesion> {
    SESION.with(|s| s.borrow().clone())
}

pub fn usuario_id() -> Option<String> {
    sesion().map(|s| s.usuario_id()).filter(|s| !s.is_empty())
}

fn guardar(s: Option<Sesion>) {
    if let Some(st) = storage() {
        match &s {
            Some(x) => {
                let _ = st.set_item(CLAVE_SESION, &serde_json::to_string(x).unwrap_or_default());
            }
            None => {
                let _ = st.remove_item(CLAVE_SESION);
            }
        }
    }
    SESION.with(|x| *x.borrow_mut() = s);
}

/// URL a la que vuelve Discord: la página del panel (sin hash ni query).
fn url_panel() -> String {
    let l = web_sys::window().unwrap().location();
    format!("{}{}", l.origin().unwrap_or_default(), l.pathname().unwrap_or_default())
}

fn b64url(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Genera el par verificador/desafío de PKCE y guarda el verificador hasta la vuelta.
fn nuevo_pkce() -> String {
    let mut buf = [0u8; 48];
    let _ = getrandom::getrandom(&mut buf);
    let verificador = b64url(&buf);
    if let Some(st) = storage() {
        let _ = st.set_item(CLAVE_PKCE, &verificador);
    }
    b64url(&Sha256::digest(verificador.as_bytes()))
}

fn params_oauth(desafio: &str) -> String {
    format!(
        "provider=discord&redirect_to={}&scopes={}&code_challenge={}&code_challenge_method=s256&prompt=none",
        encode(&url_panel()),
        encode(SCOPES),
        desafio
    )
}

/// Va a Discord para entrar (o crear la cuenta). No vuelve: redirige la página.
pub fn entrar_con_discord() {
    let url = format!("{}/auth/v1/authorize?{}", url_base(), params_oauth(&nuevo_pkce()));
    let _ = web_sys::window().unwrap().location().assign(&url);
}

/// Vincula Discord a una cuenta ya logueada (linkIdentity).
pub async fn vincular_discord() -> Result<(), Error> {
    let url = format!(
        "{}/auth/v1/user/identities/authorize?{}&skip_http_redirect=true",
        url_base(),
        params_oauth(&nuevo_pkce())
    );
    let h = vec![("apikey", anon_key()), ("Authorization", format!("Bearer {}", token().await))];
    let r = http("GET", &url, &h, None).await?.ok()?;
    let v: serde_json::Value = serde_json::from_str(&r.texto).unwrap_or_default();
    let destino = v.get("url").and_then(|x| x.as_str()).ok_or_else(|| Error::nuevo("No se pudo conectar con Discord."))?;
    let _ = web_sys::window().unwrap().location().assign(destino);
    Ok(())
}

/// Texto de error de Discord para mostrar al volver (`errorDeDiscord` del original).
fn texto_error_discord(e: &str) -> String {
    let l = e.to_lowercase();
    if l.contains("already linked") || l.contains("already exists") || l.contains("already registered") {
        "Ese Discord ya está vinculado a otra cuenta del panel.".into()
    } else if l.contains("access_denied") || l.contains("denied") || l.contains("cancel") {
        "No se autorizó en Discord. Probá de nuevo.".into()
    } else if l.contains("manual linking") {
        "Vincular Discord todavía no está habilitado. Avisale al Administrador Web.".into()
    } else {
        format!("No se pudo conectar con Discord: {e}")
    }
}

fn parametros(cadena: &str) -> Vec<(String, String)> {
    let c = cadena.trim_start_matches(['?', '#']);
    let c = c.strip_prefix('/').map(|x| x.split_once('?').map(|(_, q)| q).unwrap_or("")).unwrap_or(c);
    c.split('&')
        .filter(|p| !p.is_empty())
        .filter_map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            let v = js_sys::decode_uri_component(&v.replace('+', " ")).ok()?.as_string()?;
            Some((k.to_string(), v))
        })
        .collect()
}

/// Al arrancar: procesa la vuelta de Discord (`?code=` o error) y carga la sesión guardada.
/// Devuelve un texto de error para mostrar si Discord devolvió uno.
pub async fn iniciar() -> Option<String> {
    let w = web_sys::window().unwrap();
    let l = w.location();
    let search = l.search().unwrap_or_default();
    let hash = l.hash().unwrap_or_default();
    let mut ps = parametros(&search);
    ps.extend(parametros(&hash));
    let get = |k: &str| ps.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
    let mut error = None;
    let limpiar = || {
        if let Ok(h) = w.history() {
            let _ = h.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&l.pathname().unwrap_or_default()));
        }
    };

    if let Some(e) = get("error_description").or_else(|| get("error")) {
        error = Some(texto_error_discord(&e));
        limpiar();
    } else if let Some(code) = get("code") {
        limpiar();
        let verificador = storage().and_then(|s| s.get_item(CLAVE_PKCE).ok().flatten()).unwrap_or_default();
        if let Some(st) = storage() {
            let _ = st.remove_item(CLAVE_PKCE);
        }
        let cuerpo = serde_json::json!({ "auth_code": code, "code_verifier": verificador }).to_string();
        let url = format!("{}/auth/v1/token?grant_type=pkce", url_base());
        let h = vec![("apikey", anon_key()), ("Content-Type", "application/json".to_string())];
        match http("POST", &url, &h, Some(Cuerpo::Texto(cuerpo))).await.and_then(|r| r.ok()) {
            Ok(r) => match serde_json::from_str::<RespSesion>(&r.texto) {
                Ok(s) => guardar(Some(s.into())),
                Err(_) => error = Some("No se pudo iniciar la sesión con Discord.".into()),
            },
            Err(e) => error = Some(texto_error_discord(&e.mensaje)),
        }
        return error;
    }

    // Sesión guardada de una visita anterior
    let guardada = storage()
        .and_then(|s| s.get_item(CLAVE_SESION).ok().flatten())
        .and_then(|t| serde_json::from_str::<Sesion>(&t).ok());
    SESION.with(|x| *x.borrow_mut() = guardada);
    if sesion().is_some() && vence_pronto(0.0) {
        let _ = refrescar().await;
    }
    error
}

fn vence_pronto(margen_seg: f64) -> bool {
    sesion().map(|s| s.expires_at - js_sys::Date::now() / 1000.0 <= margen_seg).unwrap_or(false)
}

/// Pide un access token nuevo con el refresh token. Si falla por token inválido, cierra la sesión local.
pub async fn refrescar() -> Result<(), Error> {
    // Un solo refresco a la vez: los demás esperan al que está en curso.
    if REFRESCANDO.with(|r| r.get()) {
        while REFRESCANDO.with(|r| r.get()) {
            gloo_timers::future::TimeoutFuture::new(50).await;
        }
        return Ok(());
    }
    let Some(s) = sesion() else { return Ok(()) };
    REFRESCANDO.with(|r| r.set(true));
    let url = format!("{}/auth/v1/token?grant_type=refresh_token", url_base());
    let h = vec![("apikey", anon_key()), ("Content-Type", "application/json".to_string())];
    let cuerpo = serde_json::json!({ "refresh_token": s.refresh_token }).to_string();
    let res = http("POST", &url, &h, Some(Cuerpo::Texto(cuerpo))).await;
    REFRESCANDO.with(|r| r.set(false));
    let r = res?;
    if (400..500).contains(&r.status) {
        guardar(None);
        return Err(Error::nuevo("Tu sesión venció. Volvé a entrar con Discord."));
    }
    let r = r.ok()?;
    let nueva: RespSesion = serde_json::from_str(&r.texto).map_err(|_| Error::nuevo("Respuesta de sesión inválida."))?;
    guardar(Some(nueva.into()));
    Ok(())
}

/// Token para las llamadas: el de la sesión (refrescándolo si está por vencer) o la clave anon.
pub async fn token() -> String {
    if sesion().is_some() && vence_pronto(60.0) {
        let _ = refrescar().await;
    }
    sesion().map(|s| s.access_token).unwrap_or_else(anon_key)
}

/// Re-lee el usuario de Auth (identidades incluidas).
pub async fn actualizar_usuario() -> Result<(), Error> {
    let url = format!("{}/auth/v1/user", url_base());
    let h = vec![("apikey", anon_key()), ("Authorization", format!("Bearer {}", token().await))];
    let r = http("GET", &url, &h, None).await?.ok()?;
    let u: serde_json::Value = serde_json::from_str(&r.texto).unwrap_or_default();
    if let Some(mut s) = sesion() {
        s.user = u;
        guardar(Some(s));
    }
    Ok(())
}

/// Cierra la sesión. `global` = en todos los dispositivos.
pub async fn salir(global: bool) -> Result<(), Error> {
    let t = sesion().map(|s| s.access_token);
    guardar(None);
    if let Some(t) = t {
        let url = format!("{}/auth/v1/logout?scope={}", url_base(), if global { "global" } else { "local" });
        let h = vec![("apikey", anon_key()), ("Authorization", format!("Bearer {t}"))];
        let r = http("POST", &url, &h, None).await?;
        if global {
            r.ok()?;
        }
    }
    Ok(())
}

/// Mantiene la sesión viva: refresca el token antes de que venza.
pub fn mantener_viva() {
    wasm_bindgen_futures::spawn_local(async {
        loop {
            gloo_timers::future::TimeoutFuture::new(30_000).await;
            if sesion().is_some() && vence_pronto(120.0) {
                let _ = refrescar().await;
            }
        }
    });
}
