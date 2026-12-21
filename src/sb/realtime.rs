//! Supabase Realtime (protocolo Phoenix sobre WebSocket).
//!
//! Mejora respecto del original: UN solo socket y UN solo canal para todas las tablas (el original abría un canal por
//! suscripción), reconexión automática con espera creciente, y avisos agrupados (`suscribir_vista`) para que una ráfaga
//! de cambios dispare una sola recarga en vez de una por fila.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{MessageEvent, WebSocket};

use super::{anon_key, auth, url_base};

/// Tablas publicadas en `supabase_realtime` (ver schema.sql).
pub const TABLAS: [&str; 15] = [
    "registros",
    "miembros",
    "eventos",
    "reglamento",
    "actividades",
    "foro_temas",
    "foro_comentarios",
    "inactividades",
    "perfiles",
    "ascensos_revisiones",
    "tropas",
    "bu_pendientes",
    "anuncios",
    "herramientas_bloqueadas",
    "revisiones_actividad",
];

const TOPICO: &str = "realtime:panel";

#[derive(Clone, Debug)]
pub struct Cambio {
    pub tabla: String,
    /// INSERT | UPDATE | DELETE
    pub tipo: String,
    pub nuevo: serde_json::Value,
    pub viejo: serde_json::Value,
}

type Oyente = Rc<dyn Fn(&Cambio)>;

struct Estado {
    ws: Option<WebSocket>,
    oyentes: Vec<(u64, Vec<String>, Oyente)>,
    siguiente: u64,
    referencia: u64,
    token_enviado: String,
    activo: bool,
    intentos: u32,
    _cierres: Vec<Closure<dyn FnMut(JsValue)>>,
}

thread_local! {
    static RT: RefCell<Estado> = RefCell::new(Estado {
        ws: None, oyentes: vec![], siguiente: 1, referencia: 1, token_enviado: String::new(),
        activo: false, intentos: 0, _cierres: vec![],
    });
    static LATIDO: Cell<bool> = const { Cell::new(false) };
}

fn siguiente_ref() -> String {
    RT.with(|r| {
        let mut r = r.borrow_mut();
        r.referencia += 1;
        r.referencia.to_string()
    })
}

fn enviar(v: serde_json::Value) {
    RT.with(|r| {
        if let Some(ws) = &r.borrow().ws {
            if ws.ready_state() == WebSocket::OPEN {
                let _ = ws.send_with_str(&v.to_string());
            }
        }
    });
}

/// Abre la conexión (después de iniciar sesión). Idempotente.
pub fn conectar() {
    if RT.with(|r| r.borrow().activo) {
        return;
    }
    RT.with(|r| r.borrow_mut().activo = true);
    abrir();
    if !LATIDO.with(|l| l.replace(true)) {
        wasm_bindgen_futures::spawn_local(async {
            loop {
                gloo_timers::future::TimeoutFuture::new(25_000).await;
                if !RT.with(|r| r.borrow().activo) {
                    continue;
                }
                enviar(serde_json::json!({ "topic": "phoenix", "event": "heartbeat", "payload": {}, "ref": siguiente_ref() }));
                // Si el token se refrescó, se lo pasamos al canal para que siga recibiendo cambios.
                let t = auth::token().await;
                if RT.with(|r| r.borrow().token_enviado != t) {
                    RT.with(|r| r.borrow_mut().token_enviado = t.clone());
                    enviar(serde_json::json!({ "topic": TOPICO, "event": "access_token", "payload": { "access_token": t }, "ref": siguiente_ref() }));
                }
            }
        });
    }
}

/// Cierra la conexión (al salir de la cuenta) y olvida todas las suscripciones.
pub fn desconectar() {
    RT.with(|r| {
        let mut r = r.borrow_mut();
        r.activo = false;
        r.oyentes.clear();
        if let Some(ws) = r.ws.take() {
            ws.set_onclose(None);
            let _ = ws.close();
        }
        r._cierres.clear();
    });
}

fn abrir() {
    let base = url_base().replacen("https://", "wss://", 1).replacen("http://", "ws://", 1);
    let url = format!("{base}/realtime/v1/websocket?apikey={}&vsn=1.0.0", anon_key());
    let Ok(ws) = WebSocket::new(&url) else { return reintentar() };

    let al_abrir = Closure::<dyn FnMut(JsValue)>::new(move |_| {
        RT.with(|r| r.borrow_mut().intentos = 0);
        wasm_bindgen_futures::spawn_local(async {
            let t = auth::token().await;
            RT.with(|r| r.borrow_mut().token_enviado = t.clone());
            let cambios: Vec<_> = TABLAS
                .iter()
                .map(|t| serde_json::json!({ "event": "*", "schema": "public", "table": t }))
                .collect();
            enviar(serde_json::json!({
                "topic": TOPICO, "event": "phx_join", "ref": siguiente_ref(),
                "payload": {
                    "config": { "broadcast": { "self": false }, "presence": { "key": "" }, "postgres_changes": cambios },
                    "access_token": t
                }
            }));
        });
    });
    let al_mensaje = Closure::<dyn FnMut(JsValue)>::new(move |e: JsValue| {
        let Ok(e) = e.dyn_into::<MessageEvent>() else { return };
        let Some(txt) = e.data().as_string() else { return };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) else { return };
        if v.get("event").and_then(|x| x.as_str()) != Some("postgres_changes") {
            return;
        }
        let d = &v["payload"]["data"];
        let cambio = Cambio {
            tabla: d["table"].as_str().unwrap_or_default().to_string(),
            tipo: d["type"].as_str().or_else(|| d["eventType"].as_str()).unwrap_or_default().to_string(),
            nuevo: d.get("record").cloned().unwrap_or_default(),
            viejo: d.get("old_record").cloned().unwrap_or_default(),
        };
        let oyentes: Vec<Oyente> = RT.with(|r| {
            r.borrow()
                .oyentes
                .iter()
                .filter(|(_, ts, _)| ts.iter().any(|t| *t == cambio.tabla))
                .map(|(_, _, f)| f.clone())
                .collect()
        });
        for f in oyentes {
            f(&cambio);
        }
    });
    let al_cerrar = Closure::<dyn FnMut(JsValue)>::new(move |_| {
        if RT.with(|r| r.borrow().activo) {
            reintentar();
        }
    });
    ws.set_onopen(Some(al_abrir.as_ref().unchecked_ref()));
    ws.set_onmessage(Some(al_mensaje.as_ref().unchecked_ref()));
    ws.set_onclose(Some(al_cerrar.as_ref().unchecked_ref()));
    RT.with(|r| {
        let mut r = r.borrow_mut();
        r.ws = Some(ws);
        r._cierres = vec![al_abrir, al_mensaje, al_cerrar];
    });
}

fn reintentar() {
    let n = RT.with(|r| {
        let mut r = r.borrow_mut();
        r.intentos += 1;
        r.ws = None;
        r.intentos
    });
    let espera = [1_000u32, 2_000, 5_000, 10_000, 30_000][(n as usize - 1).min(4)];
    wasm_bindgen_futures::spawn_local(async move {
        gloo_timers::future::TimeoutFuture::new(espera).await;
        if RT.with(|r| r.borrow().activo && r.borrow().ws.is_none()) {
            abrir();
        }
    });
}

/// Escucha cada cambio de esas tablas. Devuelve un id para `cancelar`.
pub fn suscribir(tablas: &[&str], f: impl Fn(&Cambio) + 'static) -> u64 {
    RT.with(|r| {
        let mut r = r.borrow_mut();
        let id = r.siguiente;
        r.siguiente += 1;
        r.oyentes.push((id, tablas.iter().map(|t| t.to_string()).collect(), Rc::new(f)));
        id
    })
}

pub fn cancelar(id: u64) {
    RT.with(|r| r.borrow_mut().oyentes.retain(|(i, _, _)| *i != id));
}

/// Para vistas: llama `f` UNA vez cuando hay cambios en esas tablas (agrupa ráfagas de 400 ms)
/// y se cancela sola cuando la vista se cierra.
pub fn suscribir_vista(tablas: &[&str], f: impl Fn() + 'static) {
    let f = Rc::new(f);
    let pendiente = Rc::new(Cell::new(false));
    let mi_id = Rc::new(Cell::new(0u64));
    let mi_id2 = mi_id.clone();
    let id = suscribir(tablas, move |_| {
        if pendiente.replace(true) {
            return;
        }
        let f = f.clone();
        let pendiente = pendiente.clone();
        let mi_id = mi_id2.clone();
        wasm_bindgen_futures::spawn_local(async move {
            gloo_timers::future::TimeoutFuture::new(400).await;
            pendiente.set(false);
            // Si la vista se cerró mientras esperábamos, no hacemos nada.
            if RT.with(|r| r.borrow().oyentes.iter().any(|(i, _, _)| *i == mi_id.get())) {
                f();
            }
        });
    });
    mi_id.set(id);
    leptos::prelude::on_cleanup(move || cancelar(id));
}
