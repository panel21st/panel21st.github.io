//! Estado global de la app (señales de Leptos) y reglas de permisos de la interfaz.
//! La base de datos controla lo mismo (RLS + RPC); esto solo decide qué se muestra.

use std::cell::{OnceCell, RefCell};
use std::collections::HashSet;
use std::sync::Arc;

use leptos::prelude::*;

use crate::config::{self, RANGO_ADMIN, RANGO_USA_BLOQUEADAS};
use crate::modelos::{Miembro, Perfil};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pantalla {
    Cargando,
    /// Falta completar `config.json`.
    SinConfig,
    Acceso,
    Espera,
    App,
}

/// Ruta del hash: `#/{id}?{query}`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ruta {
    pub id: String,
    pub params: Vec<(String, String)>,
}

impl Ruta {
    pub fn desde_hash(hash: &str) -> Ruta {
        let h = hash.trim_start_matches('#').trim_start_matches('/');
        let (id, q) = h.split_once('?').unwrap_or((h, ""));
        let params = q
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (k, v) = p.split_once('=').unwrap_or((p, ""));
                let dec = |s: &str| js_sys::decode_uri_component(&s.replace('+', " ")).ok().and_then(|x| x.as_string()).unwrap_or_default();
                (dec(k), dec(v))
            })
            .collect();
        Ruta { id: if id.is_empty() { "inicio".into() } else { id.to_string() }, params }
    }
    pub fn param(&self, k: &str) -> Option<String> {
        self.params.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone())
    }
}

#[derive(Clone, Copy)]
pub struct App {
    pub pantalla: RwSignal<Pantalla>,
    pub perfil: RwSignal<Option<Perfil>>,
    /// Miembro de la legión vinculado a la cuenta.
    pub miembro: RwSignal<Option<Miembro>>,
    pub bloqueadas: RwSignal<Vec<String>>,
    pub ajustes: RwSignal<serde_json::Map<String, serde_json::Value>>,
    pub ruta: RwSignal<Ruta>,
    /// Se incrementa para volver a dibujar la vista actual ("re-navegar").
    pub version: RwSignal<u32>,
    /// Cuentas pendientes de aprobación (Mariscal y Administrador Web).
    pub pendientes: RwSignal<usize>,
    pub ordenando: RwSignal<bool>,
    pub menu_abierto: RwSignal<bool>,
    /// Ids de la BU actual (planilla de BU más reciente). None = todavía no se cargó.
    pub ids_bu: RwSignal<Option<Arc<HashSet<i64>>>>,
    /// El usuario tocó "Corregir mis datos" en la pantalla de espera.
    pub corrigiendo_datos: RwSignal<bool>,
}

thread_local! {
    static APP: OnceCell<App> = const { OnceCell::new() };
    static CARGANDO_BU: RefCell<bool> = const { RefCell::new(false) };
}

/// Crea el estado (una sola vez, dentro del componente raíz).
pub fn crear() -> App {
    let a = App {
        pantalla: RwSignal::new(Pantalla::Cargando),
        perfil: RwSignal::new(None),
        miembro: RwSignal::new(None),
        bloqueadas: RwSignal::new(vec![]),
        ajustes: RwSignal::new(Default::default()),
        ruta: RwSignal::new(Ruta::desde_hash(&crate::util::window().location().hash().unwrap_or_default())),
        version: RwSignal::new(0),
        pendientes: RwSignal::new(0),
        ordenando: RwSignal::new(crate::util::storage_get("bd21_ordenando").as_deref() == Some("1")),
        menu_abierto: RwSignal::new(false),
        ids_bu: RwSignal::new(None),
        corrigiendo_datos: RwSignal::new(false),
    };
    APP.with(|x| {
        let _ = x.set(a);
    });
    a
}

/// Estado global (se puede usar desde cualquier lado, también después de un `.await`).
pub fn app() -> App {
    APP.with(|x| *x.get().expect("estado no creado"))
}

impl App {
    pub fn mi_rango(&self) -> i32 {
        self.perfil.with(|p| p.as_ref().map(|p| p.rango).unwrap_or(0))
    }
    pub fn es_admin(&self) -> bool {
        self.mi_rango() >= RANGO_ADMIN
    }
    pub fn mi_perfil_id(&self) -> String {
        self.perfil.with(|p| p.as_ref().map(|p| p.id.clone()).unwrap_or_default())
    }
    pub fn mi_miembro_id(&self) -> Option<i64> {
        self.perfil.with(|p| p.as_ref().and_then(|p| p.miembro_id))
    }
    pub fn soy_elite(&self) -> bool {
        self.miembro.with(|m| m.as_ref().map(|m| m.es_elite()).unwrap_or(false))
    }
    pub fn bloqueada(&self, id: &str) -> bool {
        self.bloqueadas.with(|b| b.iter().any(|x| x == id))
    }
    /// Herramienta bloqueada y mi rango no alcanza para usarla.
    pub fn sin_permiso_bloqueada(&self, id: &str) -> bool {
        self.bloqueada(id) && self.mi_rango() < RANGO_USA_BLOQUEADAS
    }
    /// Secciones que puede ver la cuenta.
    pub fn secciones_visibles(&self) -> Vec<&'static config::Seccion> {
        let r = self.mi_rango();
        config::SECCIONES.iter().filter(|s| r >= s.rango_minimo).collect()
    }
    /// Planillas: solo el Administrador Web las edita a mano. Resto de secciones: comandante en adelante.
    pub fn puede_editar_seccion(&self, id: &str) -> bool {
        self.es_admin() || (config::planilla(id).is_none() && self.mi_rango() >= 6)
    }
    /// Perfiles ajenos: oficial en adelante ve élites, suboficiales y de ahí para abajo; comandante en adelante, a todos.
    pub fn puede_ver_perfil(&self, m: &Miembro) -> bool {
        let r = self.mi_rango();
        Some(m.id) == self.mi_miembro_id() || self.es_admin() || r >= 6 || (r >= 4 && !matches!(m.categoria.as_str(), "oficiales" | "comandantes"))
    }
    /// Qué actividades puede registrar cada rango (la base controla lo mismo).
    pub fn puede_tipo_actividad(&self, tipo: &str, en_bu: bool) -> bool {
        let r = self.mi_rango();
        if r < 2 {
            return false;
        }
        if r >= 6 {
            return true;
        }
        match tipo {
            "ent_esp" | "try_esp" => self.soy_elite(),
            "ent_21" | "rol_pj" | "minirol" | "try_21" => r >= 3,
            "ent_bu" => r >= 3 && en_bu,
            "try_bu" => r >= 4,
            _ => false,
        }
    }
    /// Qué actividades puede programar cada rango en el calendario.
    pub fn puede_tipo_evento(&self, nombre: &str, en_bu: bool) -> bool {
        let r = self.mi_rango();
        if r < 2 {
            return false;
        }
        if r >= 6 {
            return true;
        }
        match nombre {
            "Capacitación élite" => self.soy_elite(),
            "Entrenamiento 21" | "Rol de PJ" | "Mini rol" => r >= 3,
            "Entrenamiento BU" => r >= 4 || (r >= 3 && en_bu),
            "Try Blackout Unit" | "Misión" => r >= 4,
            _ => false,
        }
    }
    /// Vuelve a dibujar la vista actual.
    pub fn recargar(&self) {
        self.version.update(|v| *v += 1);
    }
}

/// Ids de la BU actual (cacheados hasta cerrar sesión o hasta `invalidar_bu`).
pub async fn ids_bu() -> Arc<HashSet<i64>> {
    let a = app();
    if let Some(s) = a.ids_bu.get_untracked() {
        return s;
    }
    if CARGANDO_BU.with(|c| c.replace(true)) {
        // Otra vista ya lo está cargando: esperamos.
        loop {
            gloo_timers::future::TimeoutFuture::new(40).await;
            if let Some(s) = a.ids_bu.get_untracked() {
                return s;
            }
            if !CARGANDO_BU.with(|c| *c.borrow()) {
                break;
            }
        }
    }
    let s: Arc<HashSet<i64>> = Arc::new(crate::api::ids_bu_actual().await.unwrap_or_default().into_iter().collect());
    a.ids_bu.set(Some(s.clone()));
    CARGANDO_BU.with(|c| *c.borrow_mut() = false);
    s
}

pub fn invalidar_bu() {
    app().ids_bu.set(None);
}
