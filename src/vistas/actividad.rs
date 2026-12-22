//! Registrar actividad: formulario, informes para Discord y "Tus últimas actividades".
//!
//! Mejoras respecto del original (spec C §11):
//! - Vista previa con la misma aplicabilidad que el servidor: categoría vigente en la fecha (historial de rangos) y BU solo
//!   si la persona está en el plantel (el original mostraba "+1 en BU" a cualquiera).
//! - La rama elegida por un comandante en una Capacitación élite se envía (el original mandaba `null`).
//! - Fechas, hora y contador de anulación con la hora de España sincronizada con el servidor (no el reloj del navegador).
//! - "Tus últimas actividades" trae solo las 4 que se muestran (el original bajaba todo el historial en cada cambio).
//! - Si una planilla del mes está bloqueada, el error lo explica.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::{Datelike, Timelike};
use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{json, Value};
use wasm_bindgen::JsCast;

use crate::api;
use crate::config::{self, color_tipo_act, MINUTOS_ANULAR, RANGOS_LEGION};
use crate::enlaces;
use crate::estado::{app, Ruta};
use crate::modelos::{miembro_en_fecha, ordenar_miembros, Actividad, HistorialRango, Miembro, TipoActividad};
use crate::sb::realtime::suscribir_vista;
use crate::sb::rest::{de, rpc};
use crate::sb::Error;
use crate::ui::fecha::SelectorFecha;
use crate::ui::{aviso, aviso_error, confirmar, fallo, tildado, valor, Vacio};
use crate::util::{self, nombre_mes, nombre_plano, plural};

// ------------------------------------------------------------------ constantes

const CATS_FORMULARIO: [&str; 3] = ["comandantes", "oficiales", "suboficiales"];
/// Trys: se registran solo a nombre de quien la hizo (una actividad por persona evaluada).
const TIPOS_SIN_ACOMP: [&str; 2] = ["try_21", "try_esp"];
/// Trys con resultado (quiénes ingresaron y quiénes no).
const TRYS_CON_RESULTADO: [&str; 3] = ["try_21", "try_esp", "try_bu"];
/// Dónde existe "Con HCEU" y dónde viene marcado por defecto.
const TIPOS_CON_HCEU: [&str; 5] = ["ent_21", "ent_esp", "ent_bu", "rol_pj", "try_bu"];
const TIPOS_HCEU_DEFECTO: [&str; 4] = ["ent_21", "ent_esp", "ent_bu", "rol_pj"];
const ENTRENAMIENTOS: [&str; 3] = ["ent_21", "ent_bu", "ent_esp"];
const ESPECIALIZACIONES: [(&str, &str); 3] = [("ASE", "Asalto"), ("APE", "Apoyo"), ("RNE", "Reconocimiento")];
const LISTAS: [&str; 2] = ["pasaron", "no_pasaron"];

const LINEA: &str = "―――――――";

fn nombre_esp(e: &str) -> Option<&'static str> {
    ESPECIALIZACIONES.iter().find(|(k, _)| *k == e).map(|(_, n)| *n)
}
fn sigla_esp(e: &str) -> &'static str {
    match e {
        "ASE" => "AS",
        "APE" => "AP",
        "RNE" => "RN",
        _ => "",
    }
}
/// Especialización de una élite (ARC cuenta como Reconocimiento).
fn esp_de_elite(e: &str) -> &'static str {
    match e {
        "ASE" => "ASE",
        "APE" => "APE",
        "RNE" | "ARC" => "RNE",
        _ => "",
    }
}

// ------------------------------------------------------------------ helpers compartidos con Inactividad y Debrief

/// Quita backticks, colapsa espacios y recorta.
pub(crate) fn limpia_txt(v: &str) -> String {
    v.replace('`', "").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Mención de Discord: con el ID numérico arroba de verdad; si no, el usuario o "GRADO Nombre".
pub(crate) fn mencion(m: &Miembro) -> String {
    let d = m.discord_id.as_deref().unwrap_or("").trim().trim_start_matches('@');
    if (15..=21).contains(&d.len()) && d.chars().all(|c| c.is_ascii_digit()) {
        format!("<@{d}>")
    } else if !d.is_empty() {
        format!("@{d}")
    } else {
        m.nombre_completo()
    }
}

/// Copia al portapapeles y dice si se pudo (sin portapapeles disponible → false, sin romper).
pub(crate) async fn copiar_texto(t: &str) -> bool {
    let nav = util::window().navigator();
    let hay = js_sys::Reflect::get(&nav, &"clipboard".into()).map(|v| !v.is_undefined() && !v.is_null()).unwrap_or(false);
    if !hay {
        return false;
    }
    wasm_bindgen_futures::JsFuture::from(nav.clipboard().write_text(t)).await.is_ok()
}

/// `el.scrollIntoView({ block: 'nearest' })`.
fn scroll_cercano(el: &web_sys::Element) {
    let o = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&o, &"block".into(), &"nearest".into());
    if let Ok(f) = js_sys::Reflect::get(el, &"scrollIntoView".into()) {
        if let Some(f) = f.dyn_ref::<js_sys::Function>() {
            let _ = f.call1(el, &o);
        }
    }
}

/// "1 hora y 10 minutos", "45 minutos", "2 horas".
fn texto_duracion(min: i64) -> String {
    let (h, m) = (min / 60, min % 60);
    let mut p = vec![];
    if h > 0 {
        p.push(format!("{h} hora{}", if h > 1 { "s" } else { "" }));
    }
    if m > 0 {
        p.push(format!("{m} minuto{}", if m > 1 { "s" } else { "" }));
    }
    p.join(" y ")
}

/// "GRADO Nombre (DS: x)" de una lista de resultados guardada.
fn texto_resultado(lista: Option<&Value>) -> String {
    lista
        .and_then(|l| l.as_array())
        .map(|l| {
            l.iter()
                .map(|x| {
                    let s = |k: &str| x.get(k).map(|v| v.as_str().map(String::from).unwrap_or_else(|| if v.is_null() { String::new() } else { v.to_string() })).unwrap_or_default();
                    let g = if s("grado").is_empty() { s("numero") } else { s("grado") };
                    let d = s("discord");
                    format!("{g} {}{}", s("nombre"), if d.is_empty() { String::new() } else { format!(" (DS: {d})") }).trim().to_string()
                })
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn mensaje_error(e: &Error, fecha: &str) {
    if e.mensaje.to_lowercase().contains("celda est") && e.mensaje.to_lowercase().contains("bloqueada") {
        let (a, m) = util::parse_fecha(fecha).map(|d| (d.year(), d.month())).unwrap_or_else(|| (util::hoy().year(), util::hoy().month()));
        aviso_error(format!(
            "{} Alguna planilla de {} {a} está bloqueada y no se puede sumar: pedile a la Comandancia que la desbloquee.",
            e.mensaje.trim_end(),
            nombre_mes(m)
        ));
    } else {
        fallo(e);
    }
}

// ------------------------------------------------------------------ datos

struct Ctx {
    tipos: Vec<TipoActividad>,
    usables: Vec<TipoActividad>,
    por_id: HashMap<i64, Miembro>,
    yo: Option<Miembro>,
    candidatos: Vec<Miembro>,
    ids_bu: Arc<HashSet<i64>>,
    historial: Vec<HistorialRango>,
}

impl Ctx {
    fn tipo(&self, id: &str) -> Option<&TipoActividad> {
        self.tipos.iter().find(|t| t.id == id)
    }
    fn nombre_tipo(&self, id: &str) -> String {
        self.tipo(id).map(|t| t.nombre.clone()).unwrap_or_else(|| id.to_string())
    }
    fn etiqueta(&self, id: i64) -> String {
        self.por_id.get(&id).map(|m| format!("{} {}", m.grado(), m.nombre)).unwrap_or_else(|| format!("#{id}"))
    }
    /// En qué planillas cuenta cada persona en la fecha (igual que `registrar_actividad`).
    fn registro_aplica(&self, registro: &str, m: &Miembro, fecha: &str) -> bool {
        match registro {
            "oficiales" | "suboficiales" => {
                let cat = miembro_en_fecha(m, &self.historial, fecha).categoria;
                if registro == "oficiales" {
                    cat == "comandantes" || cat == "oficiales"
                } else {
                    cat == "suboficiales"
                }
            }
            "elites" => !m.elite().is_empty(),
            "bu" => self.ids_bu.contains(&m.id),
            _ => false,
        }
    }
}

async fn cargar() -> Result<Ctx, Error> {
    let a = app();
    let mi = a.mi_miembro_id();
    let (t, m, bu, h) =
        futures::join!(api::listar_tipos_actividad(), api::listar_miembros(), crate::estado::ids_bu(), api::listar_historial_rangos());
    let (tipos, miembros) = (t?, m?);
    let historial = h.unwrap_or_default();
    let en_bu = mi.map(|id| bu.contains(&id)).unwrap_or(false);
    let usables: Vec<TipoActividad> = tipos.iter().filter(|t| t.activo && a.puede_tipo_actividad(&t.id, en_bu)).cloned().collect();
    let yo = mi.and_then(|id| miembros.iter().find(|m| m.id == id).cloned());
    let mut candidatos: Vec<Miembro> = miembros
        .iter()
        .filter(|m| m.activo && (CATS_FORMULARIO.contains(&m.categoria.as_str()) || m.es_elite()) && Some(m.id) != yo.as_ref().map(|y| y.id))
        .cloned()
        .collect();
    ordenar_miembros(&mut candidatos);
    let por_id = miembros.into_iter().map(|m| (m.id, m)).collect();
    Ok(Ctx { tipos, usables, por_id, yo, candidatos, ids_bu: bu, historial })
}

// ------------------------------------------------------------------ vista

#[component]
pub fn RegistrarActividad(ruta: Ruta) -> impl IntoView {
    let _ = ruta;
    let datos: RwSignal<Option<Result<Arc<Ctx>, String>>> = RwSignal::new(None);
    spawn_local(async move {
        let r = cargar().await;
        if let Err(e) = &r {
            fallo(e);
        }
        datos.try_set(Some(r.map(Arc::new).map_err(|e| e.mensaje)));
    });
    move || match datos.get() {
        None => view! { <Vacio texto="Cargando…"/> }.into_any(),
        Some(Err(m)) => view! { <Vacio texto=format!("No se pudo cargar: {m}")/> }.into_any(),
        Some(Ok(ctx)) => view! { <Pagina ctx=ctx/> }.into_any(),
    }
}

#[component]
fn Pagina(ctx: Arc<Ctx>) -> impl IntoView {
    let vinculado = ctx.yo.is_some();
    // `ronda` vuelve a crear el formulario limpio tras un envío; `refrescar` vuelve a traer la lista lateral.
    let ronda = RwSignal::new(0u32);
    let refrescar = RwSignal::new(0u32);
    let c1 = ctx.clone();
    let lado = vinculado.then(|| {
        let c2 = ctx.clone();
        view! {
            <aside class="tarjeta formu-lado">
                <div class="formu-lado-cab"><h3>"Tus últimas actividades"</h3><a class="btn-link" href="#/perfil">"Ver en mi perfil"</a></div>
                <div id="mis-act"><MisActividades ctx=c2 refrescar=refrescar/></div>
            </aside>
        }
    });
    view! {
        <div class="formu-pagina">
            <div class="formu-cols" class:sola=!vinculado>
                <section class="tarjeta formu-tarjeta" id="panel-form">
                    {move || {
                        ronda.track();
                        match c1.yo.clone() {
                            None => view! {
                                <h3>"Registrar actividad"</h3>
                                <p style="color:var(--texto-2);line-height:1.5;margin:0">
                                    "Tu cuenta todavía no está vinculada a un miembro de la legión, así que no podés cargar actividades. Pedile a un administrador que la vincule desde "
                                    <strong>"Usuarios y rangos"</strong>"."
                                </p>
                            }
                            .into_any(),
                            Some(yo) => view! { <Formulario ctx=c1.clone() yo=yo ronda=ronda refrescar=refrescar/> }.into_any(),
                        }
                    }}
                </section>
                {lado}
            </div>
        </div>
    }
}

// ------------------------------------------------------------------ estado del formulario

#[derive(Clone, Debug, Default, PartialEq)]
struct PTry {
    uid: String,
    grado: String,
    nombre: String,
    discord: String,
    lista: &'static str,
}

#[derive(Clone, Debug, Default)]
struct EstInf {
    /// Último informe copiado.
    informe: String,
    link: String,
    obs: String,
}

/// Campos de cada fila del resultado de la try.
fn campos_try(modo: &str, k: usize) -> &'static [&'static str] {
    match (modo, k) {
        ("bu", 1) => &["nombre"],
        ("bu", _) => &["grado", "nombre"],
        ("", _) => &[],
        _ => &["nombre", "discord"],
    }
}
/// Lo que se dibuja en cada fila.
fn html_try(modo: &str, k: usize) -> &'static [&'static str] {
    match (modo, k) {
        ("bu", 1) => &["nombre"],
        ("bu", _) => &["grado", "nombre"],
        ("esp", 0) => &["nombre", "discordObl"],
        ("esp", _) => &["nombre", "discord"],
        ("t21", _) => &["sdo", "nombre", "discordObl"],
        _ => &[],
    }
}

fn limpio(x: &PTry) -> Value {
    let mut o = serde_json::Map::new();
    if !x.grado.is_empty() {
        o.insert("grado".into(), json!(x.grado));
    }
    o.insert("nombre".into(), json!(x.nombre));
    if !x.discord.is_empty() {
        o.insert("discord".into(), json!(x.discord));
    }
    Value::Object(o)
}

fn repetido(todos: &[PTry]) -> Option<PTry> {
    todos
        .iter()
        .enumerate()
        .find(|(i, x)| {
            let p = nombre_plano(&x.nombre);
            !p.is_empty() && todos.iter().position(|y| nombre_plano(&y.nombre) == p) != Some(*i)
        })
        .map(|(_, x)| x.clone())
}

#[derive(Clone, Copy)]
struct F {
    ctx: StoredValue<Arc<Ctx>>,
    yo: StoredValue<Miembro>,
    tipo: RwSignal<String>,
    fecha: RwSignal<String>,
    esp: RwSignal<String>,
    staff: RwSignal<String>,
    hceu: RwSignal<bool>,
    lugar: RwSignal<String>,
    duracion: RwSignal<String>,
    consistio: RwSignal<String>,
    vip: RwSignal<String>,
    seleccion: RwSignal<Vec<i64>>,
    ayudantes: RwSignal<Vec<i64>>,
    buscar: RwSignal<String>,
    res_abierto: RwSignal<bool>,
    marcado: RwSignal<usize>,
    buscar_ayud: RwSignal<String>,
    modo: RwSignal<&'static str>,
    res_try: RwSignal<[Vec<PTry>; 2]>,
    filas: RwSignal<[PTry; 2]>,
    inf: RwSignal<HashMap<String, EstInf>>,
    respaldo: RwSignal<Option<String>>,
    nota_extra: RwSignal<Option<String>>,
    enviando: RwSignal<bool>,
    uid: StoredValue<u64>,
    ta: NodeRef<leptos::html::Textarea>,
}

impl F {
    fn c(&self) -> Arc<Ctx> {
        self.ctx.get_value()
    }
    fn es(&self, id: &str) -> bool {
        self.tipo.with(|t| t == id)
    }
    fn en(&self, l: &[&str]) -> bool {
        self.tipo.with(|t| l.contains(&t.as_str()))
    }
    /// Trys individuales (Try 21st y de especialización): una actividad por persona.
    fn es_try(&self) -> bool {
        self.en(&TIPOS_SIN_ACOMP)
    }
    fn con_resultado(&self) -> bool {
        self.en(&TRYS_CON_RESULTADO)
    }
    fn es_cap(&self) -> bool {
        self.es("ent_esp")
    }
    fn es_entren(&self) -> bool {
        self.en(&ENTRENAMIENTOS)
    }
    fn yo_cmd(&self) -> bool {
        self.yo.with_value(|y| y.categoria == "comandantes")
    }
    fn mi_esp(&self) -> &'static str {
        self.yo.with_value(|y| esp_de_elite(y.elite()))
    }
    fn elige_libre(&self) -> bool {
        self.yo_cmd() || self.mi_esp().is_empty()
    }
    /// Capacitación élite de un comandante: elige la rama.
    fn elige_rama_cap(&self) -> bool {
        self.es_cap() && self.yo_cmd()
    }
    fn rama(&self) -> bool {
        self.es("try_esp") || self.elige_rama_cap()
    }
    fn elegible(&self, m: &Miembro) -> bool {
        !self.es_cap() || m.es_elite() || m.categoria == "comandantes"
    }
    fn max_acomp(&self) -> usize {
        if self.es_try() {
            0
        } else if self.es_cap() {
            2
        } else {
            1
        }
    }
    fn solo_link_hceu(&self) -> bool {
        self.hceu.get() && self.en(&TIPOS_HCEU_DEFECTO)
    }
    /// Todo menos el minirol (y los "solo link" con HCEU) lleva informe generado por la web.
    fn con_informe(&self) -> bool {
        !self.tipo.with(|t| t.is_empty()) && !self.es("minirol") && !self.solo_link_hceu()
    }
    fn con_datos(&self) -> bool {
        !self.tipo.with(|t| t.is_empty()) && !self.con_resultado() && !self.es("minirol") && !self.solo_link_hceu()
    }
    fn nuevo_uid(&self) -> String {
        let n = self.uid.get_value();
        self.uid.set_value(n + 1);
        format!("p{n}")
    }

    fn cambiar_tipo(&self, nuevo: &str) {
        if self.tipo.get_untracked() == nuevo {
            return;
        }
        self.tipo.set(nuevo.to_string());
        self.hceu.set(TIPOS_HCEU_DEFECTO.contains(&nuevo));
        let modo = match nuevo {
            "try_21" => "t21",
            "try_esp" => "esp",
            "try_bu" => "bu",
            _ => "",
        };
        if modo != self.modo.get_untracked() {
            self.modo.set(modo);
            self.res_try.set(Default::default());
            let (a, b) = (self.nuevo_uid(), self.nuevo_uid());
            self.filas.set([PTry { uid: a, lista: LISTAS[0], ..Default::default() }, PTry { uid: b, lista: LISTAS[1], ..Default::default() }]);
        }
        // Se quitan los acompañantes que ya no corresponden (no élites o por encima del máximo).
        let c = self.c();
        let antes = self.seleccion.get_untracked();
        let quedan: Vec<i64> =
            antes.iter().copied().filter(|id| c.por_id.get(id).map(|m| self.elegible(m)).unwrap_or(false)).take(self.max_acomp()).collect();
        if quedan.len() < antes.len() {
            aviso(if self.es_try() {
                "En las trys no se marca a nadie más: se quitaron los acompañantes."
            } else if self.es_cap() {
                "Se quitaron los acompañantes que no son élites o que superan el máximo."
            } else {
                "Se quitaron acompañantes que superan el máximo para este tipo."
            });
        }
        self.seleccion.set(quedan);
        if self.rama() && self.esp.get_untracked().is_empty() && !self.mi_esp().is_empty() {
            self.esp.set(self.mi_esp().to_string());
        }
    }

    // ---------- resultado de la try

    fn leer_fila(&self, k: usize) -> PTry {
        let modo = self.modo.get();
        let f = self.filas.with(|x| x[k].clone());
        let mut o = PTry { uid: f.uid.clone(), lista: LISTAS[k], ..Default::default() };
        for c in campos_try(modo, k) {
            match *c {
                "grado" => o.grado = limpia_txt(&f.grado),
                "nombre" => o.nombre = limpia_txt(&f.nombre),
                "discord" => o.discord = limpia_txt(&f.discord),
                _ => {}
            }
        }
        if modo == "t21" {
            o.grado = "SDO".into();
        }
        o
    }
    /// Lo agregado más lo que quedó escrito sin tocar el +.
    fn lista_try(&self, k: usize) -> Vec<PTry> {
        let modo = self.modo.get();
        if modo.is_empty() {
            return vec![];
        }
        let mut l = self.res_try.with(|r| r[k].clone());
        let f = self.filas.with(|x| x[k].clone());
        let algo = campos_try(modo, k).iter().any(|c| match *c {
            "grado" => !limpia_txt(&f.grado).is_empty(),
            "nombre" => !limpia_txt(&f.nombre).is_empty(),
            "discord" => !limpia_txt(&f.discord).is_empty(),
            _ => false,
        });
        if algo {
            l.push(self.leer_fila(k));
        }
        l
    }
    fn todos_try(&self) -> Vec<PTry> {
        let mut t = self.lista_try(0);
        t.extend(self.lista_try(1));
        t
    }
    fn error_persona(&self, p: &PTry) -> String {
        let modo = self.modo.get();
        if nombre_plano(&p.nombre).is_empty() {
            "Falta un nombre en el resultado de la try.".into()
        } else if modo == "bu" && p.lista == "pasaron" && p.grado.is_empty() {
            format!("Falta el rango de {} en el resultado de la try.", p.nombre)
        } else if (modo == "t21" || (modo == "esp" && p.lista == "pasaron")) && p.discord.is_empty() {
            format!("Falta el Discord de {}.", p.nombre)
        } else {
            String::new()
        }
    }
    /// Qué está mal en el resultado ("" si está bien). En la Try BU puede no haber nadie.
    fn error_try(&self) -> String {
        let todos = self.todos_try();
        if todos.is_empty() {
            return if self.es_try() {
                format!("Poné quién ingresó o quién no ({}).", if self.modo.get() == "t21" { "nombre y Discord" } else { "nombre" })
            } else {
                String::new()
            };
        }
        if let Some(e) = todos.iter().map(|p| self.error_persona(p)).find(|e| !e.is_empty()) {
            return e;
        }
        repetido(&todos).map(|r| format!("{} está repetido en el resultado de la try.", r.nombre)).unwrap_or_default()
    }
    fn agregar_try(&self, k: usize, fila: Option<web_sys::Element>) {
        let o = self.leer_fila(k);
        let mut error = self.error_persona(&o);
        if error.is_empty() && repetido(&self.todos_try()).is_some() {
            error = format!("{} ya está en la lista.", o.nombre);
        }
        if !error.is_empty() {
            aviso_error(error);
            return;
        }
        self.res_try.update(|r| r[k].push(o));
        let uid = self.nuevo_uid();
        self.filas.update(|f| f[k] = PTry { uid, lista: LISTAS[k], ..Default::default() });
        if let Some(el) = fila.and_then(|f| f.query_selector("[data-c]").ok().flatten()).and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok()) {
            let _ = el.focus();
        }
    }

    // ---------- informe

    fn falta_staff(&self) -> String {
        if limpia_txt(&self.staff.get()).is_empty() && !self.hceu.get() {
            if self.en(&TIPOS_CON_HCEU) { "Poné el staff (o marcá HCEU).".into() } else { "Poné el staff.".into() }
        } else {
            String::new()
        }
    }
    fn duracion_ok(&self) -> Option<i64> {
        let d: f64 = self.duracion.get().trim().parse().ok()?;
        (d.fract() == 0.0 && (1.0..=720.0).contains(&d)).then_some(d as i64)
    }
    fn falta_datos(&self) -> String {
        if self.con_resultado() || self.es("minirol") {
            return String::new();
        }
        if limpia_txt(&self.lugar.get()).is_empty() {
            "Poné el lugar.".into()
        } else if self.duracion_ok().is_none() {
            "Poné cuánto duró (en minutos).".into()
        } else if limpia_txt(&self.consistio.get()).is_empty() {
            "Poné en qué consistió.".into()
        } else {
            String::new()
        }
    }
    fn falta_informe(&self) -> String {
        if self.rama() && self.esp.get().is_empty() {
            return "Elegí la especialización.".into();
        }
        if self.fecha.get().is_empty() {
            return "Poné la fecha.".into();
        }
        let s = self.falta_staff();
        if !s.is_empty() {
            return s;
        }
        if self.con_resultado() {
            self.error_try()
        } else {
            self.falta_datos()
        }
    }
    /// "HCEU y Flex on duty"
    fn texto_staff(&self, duty: &str) -> String {
        let n = limpia_txt(&self.staff.get());
        match (self.hceu.get(), n.is_empty()) {
            (true, false) => format!("HCEU y {n} {duty}"),
            (_, false) => format!("{n} {duty}"),
            _ => "HCEU".into(),
        }
    }
    fn quienes(&self) -> String {
        let c = self.c();
        let yo = self.yo.get_value().id;
        std::iter::once(yo)
            .chain(self.seleccion.get())
            .map(|id| c.por_id.get(&id).map(mencion).unwrap_or_else(|| format!("#{id}")))
            .collect::<Vec<_>>()
            .join(" ")
    }
    fn texto_informe(&self, p: &PTry) -> String {
        let fecha = self.fecha.get();
        let partes: Vec<&str> = fecha.split('-').collect();
        let (a, m, d) = (partes.first().copied().unwrap_or(""), partes.get(1).copied().unwrap_or(""), partes.get(2).copied().unwrap_or(""));
        let dia = format!("`{d}/{m}/{}`", a.get(2..).unwrap_or(""));
        let staff = self.texto_staff("on duty");
        if !self.con_resultado() {
            let fecha_txt = format!("{d}/{m}/{a}");
            let quienes = self.quienes();
            let dur = texto_duracion(self.duracion.get().trim().parse::<f64>().map(|x| x as i64).unwrap_or(0));
            let lugar = limpia_txt(&self.lugar.get());
            let consistio = limpia_txt(&self.consistio.get());
            if self.es("rol_pj") {
                let raya = "---------------------------------";
                let titulo = match enlaces::emoji() {
                    Some(emo) => format!("**{emo}  [Rol de PJ 21st] {emo} **"),
                    None => "**[Rol de PJ 21st]**".to_string(),
                };
                return [
                    titulo,
                    raya.into(),
                    format!("**Fecha**: {fecha_txt}"),
                    format!("**Lugar**: {lugar}"),
                    raya.into(),
                    format!("**Realizador**: {quienes}"),
                    format!("**Staff**: {}", self.texto_staff("on Duty")),
                    raya.into(),
                    format!("**Consistió**: {consistio}"),
                    format!("**Duración**:  {dur}."),
                ]
                .join("\n");
            }
            // Entrenamiento 21st, Entrenamiento BU y Capacitación élite: mismo formato, cambia el título.
            let esp_clave = if self.elige_rama_cap() { self.esp.get() } else { self.mi_esp().to_string() };
            let titulo = if self.es("ent_bu") {
                "「Legión: 21st」 Entrenamiento BU".to_string()
            } else if self.es("ent_esp") {
                format!("「Legión: 21st」 Capacitación {}", nombre_esp(&esp_clave).unwrap_or("élite"))
            } else {
                "「Legión: 21st」".to_string()
            };
            let vip = limpia_txt(&self.vip.get());
            let mut l = vec![
                format!("**{titulo}**"),
                LINEA.into(),
                format!("> **Fecha:** {fecha_txt}"),
                LINEA.into(),
                format!("> **Entrenador:** {quienes}"),
                format!("> **Ayudante ( Staff ):** {staff}"),
            ];
            if !vip.is_empty() {
                l.push(format!("> **Ayudante ( VIP ):** {vip}"));
            }
            l.extend([LINEA.into(), format!("> **Duración:** {dur}"), format!("> **Lugar:** {lugar}"), format!("> **Consistió:** {consistio}")]);
            return l.join("\n");
        }
        if self.es("try_bu") {
            let c = self.c();
            let ayud = self.ayudantes.get();
            let ayud_txt = if ayud.is_empty() {
                "Ninguno".to_string()
            } else {
                ayud.iter().map(|id| c.por_id.get(id).map(|m| m.nombre.clone()).unwrap_or_else(|| format!("#{id}"))).collect::<Vec<_>>().join(", ")
            };
            let mut l = vec![
                "**__「Legión: 21st - Tryout de Blackout Unit (BU)」__**".to_string(),
                format!("- **Dia y Fecha:** {dia}"),
                format!("- **Realizadores:** {}", self.quienes()),
                format!("- **Ayudantes:** {ayud_txt}"),
                format!("- **Staff:** {staff}"),
            ];
            for (k, t) in [(0, "Ingresaron"), (1, "No ingresaron")] {
                let gente = self.lista_try(k);
                if !gente.is_empty() {
                    l.push(String::new());
                    l.push(format!("> **{t}**"));
                    for x in gente {
                        l.push(format!("> > {}", [x.grado.as_str(), x.nombre.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ")));
                    }
                }
            }
            return l.join("\n");
        }
        let quien = format!(
            "> {}{}{}",
            if p.grado.is_empty() { String::new() } else { format!("{} ", p.grado) },
            p.nombre,
            if p.discord.is_empty() { String::new() } else { format!("  `(DS: {} )`", p.discord) }
        );
        let cab = if p.lista == "pasaron" { "- **Ingresaron**:" } else { "- **No Ingresaron**:" };
        let titulo = if self.es("try_esp") {
            format!("**「Legión: 21st」({}) **  ", sigla_esp(&self.esp.get()))
        } else {
            "**「Legión: 21st」**".to_string()
        };
        let obs = self.est(&p.uid).obs.split_whitespace().collect::<Vec<_>>().join(" ");
        [
            titulo,
            LINEA.into(),
            format!("**__Dia y Fecha:__ ** {dia}"),
            LINEA.into(),
            format!("**( Staff ):** {staff}"),
            LINEA.into(),
            cab.into(),
            quien,
            LINEA.into(),
            format!("_**Observación o Aclaración:**_ {}", if obs.is_empty() { "Ninguna" } else { &obs }),
        ]
        .join("\n")
    }
    fn items(&self) -> Vec<PTry> {
        let p = if self.es_try() { self.todos_try() } else { vec![] };
        if p.is_empty() {
            vec![PTry { uid: "u".into(), ..Default::default() }]
        } else {
            p
        }
    }
    fn est(&self, uid: &str) -> EstInf {
        self.inf.with(|m| m.get(uid).cloned().unwrap_or_default())
    }
    /// El último informe copiado coincide con el que se generaría ahora y no falta nada.
    fn al_dia(&self, p: &PTry) -> bool {
        let t = self.est(&p.uid).informe;
        !t.is_empty() && self.falta_informe().is_empty() && t == self.texto_informe(p)
    }
    fn canal(&self) -> Option<String> {
        enlaces::canal(if self.es("rol_pj") {
            "rol_pj"
        } else if self.es_entren() {
            "entrenamientos"
        } else {
            "trys"
        })
    }
}

// ------------------------------------------------------------------ formulario

#[component]
fn Formulario(ctx: Arc<Ctx>, yo: Miembro, ronda: RwSignal<u32>, refrescar: RwSignal<u32>) -> impl IntoView {
    let hoy = util::hoy();
    let hoy_iso = util::iso(hoy);
    let min_fecha = util::iso(hoy.with_day(1).unwrap_or(hoy));
    let f = F {
        ctx: StoredValue::new(ctx.clone()),
        yo: StoredValue::new(yo.clone()),
        tipo: RwSignal::new(String::new()),
        fecha: RwSignal::new(hoy_iso.clone()),
        esp: RwSignal::new(String::new()),
        staff: RwSignal::new(String::new()),
        hceu: RwSignal::new(false),
        lugar: RwSignal::new(String::new()),
        duracion: RwSignal::new(String::new()),
        consistio: RwSignal::new(String::new()),
        vip: RwSignal::new(String::new()),
        seleccion: RwSignal::new(vec![]),
        ayudantes: RwSignal::new(vec![]),
        buscar: RwSignal::new(String::new()),
        res_abierto: RwSignal::new(false),
        marcado: RwSignal::new(0),
        buscar_ayud: RwSignal::new(String::new()),
        modo: RwSignal::new(""),
        res_try: RwSignal::new(Default::default()),
        filas: RwSignal::new(Default::default()),
        inf: RwSignal::new(HashMap::new()),
        respaldo: RwSignal::new(None),
        nota_extra: RwSignal::new(None),
        enviando: RwSignal::new(false),
        uid: StoredValue::new(1),
        ta: NodeRef::new(),
    };
    // Por defecto queda elegido Entrenamiento 21st (si la persona lo puede registrar).
    if ctx.usables.iter().any(|t| t.id == "ent_21") {
        f.cambiar_tipo("ent_21");
    }

    let botones = ctx
        .usables
        .iter()
        .map(|t| {
            let (a, b, c) = (t.id.clone(), t.id.clone(), t.id.clone());
            let estilo = format!("--c:{}", color_tipo_act(&t.id));
            view! {
                <button type="button" role="radio" data-tipo=t.id.clone() style=estilo
                    aria-checked=move || f.tipo.with(|x| *x == a).to_string()
                    class:activo=move || f.tipo.with(|x| *x == b)
                    on:click=move |_| f.cambiar_tipo(&c)>
                    <i></i>{t.nombre.clone()}
                </button>
            }
        })
        .collect_view();

    // ---------- acompañantes
    let input_acomp = NodeRef::<leptos::html::Input>::new();
    let caja_res = NodeRef::<leptos::html::Div>::new();
    let coincidencias = move || -> Vec<Miembro> {
        let q = f.buscar.get().trim().to_lowercase();
        let sel = f.seleccion.get();
        f.c()
            .candidatos
            .iter()
            .filter(|m| !sel.contains(&m.id) && f.elegible(m))
            .filter(|m| {
                let t = format!(
                    "{} {} {} {} {}",
                    m.grado(),
                    m.nombre,
                    m.discord_id.as_deref().unwrap_or(""),
                    m.nombre_iconico.as_deref().unwrap_or(""),
                    m.elite()
                )
                .to_lowercase();
                q.split_whitespace().all(|p| t.contains(p))
            })
            .cloned()
            .collect()
    };
    let enfocar_acomp = move || {
        if let Some(i) = input_acomp.get_untracked() {
            let _ = i.focus();
        }
    };
    let elegir = move |id: i64| {
        if f.seleccion.with_untracked(|s| s.len()) >= f.max_acomp() {
            return;
        }
        f.seleccion.update(|s| {
            if !s.contains(&id) {
                s.push(id);
            }
        });
        // Si alguien pasa a acompañante, deja de ser ayudante.
        f.ayudantes.update(|a| a.retain(|x| *x != id));
        f.buscar.set(String::new());
        f.marcado.set(0);
        f.res_abierto.set(true);
        enfocar_acomp();
    };
    let mostrar_marcado = move || {
        spawn_local(async move {
            gloo_timers::future::TimeoutFuture::new(0).await;
            if let Some(c) = caja_res.try_get_untracked().flatten() {
                if let Ok(Some(el)) = c.query_selector(".res-acomp.marcado") {
                    scroll_cercano(&el);
                }
            }
        });
    };
    let teclas_acomp = move |e: ev::KeyboardEvent| {
        let n = coincidencias().len();
        match e.key().as_str() {
            "ArrowDown" => {
                e.prevent_default();
                f.marcado.update(|m| *m = (*m + 1).min(n.saturating_sub(1)));
                f.res_abierto.set(true);
                mostrar_marcado();
            }
            "ArrowUp" => {
                e.prevent_default();
                f.marcado.update(|m| *m = m.saturating_sub(1));
                f.res_abierto.set(true);
                mostrar_marcado();
            }
            "Enter" => {
                e.prevent_default();
                if f.res_abierto.get_untracked() {
                    if let Some(m) = coincidencias().get(f.marcado.get_untracked().min(n.saturating_sub(1))) {
                        elegir(m.id);
                    }
                }
            }
            "Escape" => f.res_abierto.set(false),
            "Backspace" if f.buscar.with_untracked(|b| b.is_empty()) && f.seleccion.with_untracked(|s| !s.is_empty()) => {
                f.seleccion.update(|s| {
                    s.pop();
                });
            }
            _ => {}
        }
    };
    let chips_acomp = move || {
        let c = f.c();
        f.seleccion
            .get()
            .into_iter()
            .filter_map(|id| c.por_id.get(&id).cloned())
            .map(|m| {
                let id = m.id;
                view! {
                    <span class="chip-acomp"><strong>{m.grado().to_string()}</strong>{format!(" {}", m.nombre)}
                        <button type="button" aria-label=format!("Quitar a {}", m.nombre)
                            on:click=move |_| f.seleccion.update(|s| s.retain(|x| *x != id))>"×"</button>
                    </span>
                }
            })
            .collect_view()
    };
    let resultados = move || {
        let max = f.max_acomp();
        if f.seleccion.with(|s| s.len()) >= max {
            return view! { <div class="res-vacio">{format!("Ya marcaste el máximo para esta actividad ({} participantes contándote a vos).", max + 1)}</div> }
                .into_any();
        }
        let lista = coincidencias();
        if lista.is_empty() {
            return view! { <div class="res-vacio">"Nadie coincide con la búsqueda."</div> }.into_any();
        }
        let marcado = f.marcado.get().min(lista.len() - 1);
        lista
            .into_iter()
            .enumerate()
            .map(|(i, m)| {
                let id = m.id;
                let elite = m.es_elite().then(|| view! { <span class="etiqueta admin">{m.elite().to_string()}</span> });
                view! {
                    <div class="res-acomp" class:marcado=i == marcado role="option" data-elegir=id
                        on:mousedown=move |e: ev::MouseEvent| { e.prevent_default(); elegir(id); }>
                        <span class="res-rango">{m.grado().to_string()}</span><span class="res-nombre">{m.nombre.clone()}</span>
                        {elite}
                        <span class="res-cat">{config::titulo_categoria(&m.categoria)}</span>
                    </div>
                }
            })
            .collect_view()
            .into_any()
    };

    // ---------- ayudantes (Try BU)
    let candidatos_ayud = move || -> Vec<Miembro> {
        let (sel, ayu) = (f.seleccion.get(), f.ayudantes.get());
        f.c()
            .candidatos
            .iter()
            .filter(|m| CATS_FORMULARIO.contains(&m.categoria.as_str()) && !sel.contains(&m.id) && !ayu.contains(&m.id))
            .cloned()
            .collect()
    };
    // Al elegir de la lista entra solo; con Enter también acepta el nombre sin el rango.
    let agregar_ayudante = move |con_enter: bool| {
        let txt = f.buscar_ayud.get_untracked().trim().to_lowercase();
        if txt.is_empty() {
            return;
        }
        let lista = candidatos_ayud();
        let m = lista
            .iter()
            .find(|x| format!("{} {}", x.grado(), x.nombre).to_lowercase() == txt)
            .or_else(|| if con_enter { lista.iter().find(|x| x.nombre.to_lowercase() == txt) } else { None });
        if let Some(m) = m {
            let id = m.id;
            f.ayudantes.update(|a| a.push(id));
            f.buscar_ayud.set(String::new());
        }
    };
    let chips_ayud = move || {
        let c = f.c();
        f.ayudantes
            .get()
            .into_iter()
            .filter_map(|id| c.por_id.get(&id).cloned())
            .map(|m| {
                let id = m.id;
                view! {
                    <span class="chip-acomp"><strong>{m.grado().to_string()}</strong>{format!(" {}", m.nombre)}
                        <button type="button" aria-label=format!("Quitar a {}", m.nombre)
                            on:click=move |_| f.ayudantes.update(|a| a.retain(|x| *x != id))>"×"</button>
                    </span>
                }
            })
            .collect_view()
    };

    // ---------- resultado de la try
    let columnas_try = move || {
        let modo = f.modo.get();
        if modo.is_empty() {
            return ().into_any();
        }
        [0usize, 1].into_iter().map(|k| lista_try_vista(f, modo, k)).collect_view().into_any()
    };
    let nota_try = move || {
        if !f.es("try_bu") {
            return String::new();
        }
        let d = util::parse_fecha(&f.fecha.get()).unwrap_or_else(util::hoy);
        format!("Al enviar, quienes ingresaron se agregan a la planilla de Actividad BU de {} {}.", nombre_mes(d.month()), d.year())
    };

    // ---------- links e informes
    let titulo_link = move || {
        let n = f.items().len();
        if n > 1 {
            format!("Informes de las trys ({n} trys, un informe por persona)")
        } else if f.es_try() {
            "Informe de la try".into()
        } else {
            "Link del informe en Discord".into()
        }
    };
    let listos = move || -> Vec<bool> {
        let t = f.con_informe();
        f.items().iter().map(|x| t && f.al_dia(x)).collect()
    };
    let nota_informe = move || -> String {
        if let Some(n) = f.nota_extra.get() {
            return n;
        }
        if !f.con_informe() {
            return if f.solo_link_hceu() { "Con HCEU no hace falta generar el informe: pegá el link del mensaje de Discord.".into() } else { String::new() };
        }
        let falta = f.falta_informe();
        if !falta.is_empty() {
            return format!("Para generarlo: {falta}");
        }
        let items = f.items();
        let ls = listos();
        if items.iter().zip(&ls).any(|(x, l)| !f.est(&x.uid).informe.is_empty() && !l) {
            "Cambiaste datos: generalo de nuevo y actualizá el mensaje de Discord.".into()
        } else if ls.iter().any(|x| *x) {
            "Pegá cada informe en Discord, copiá el enlace del mensaje y ponelo acá.".into()
        } else {
            String::new()
        }
    };

    // ---------- vista previa
    let vista_previa = move || {
        let c = f.c();
        let tipo = f.tipo.get();
        let Some(t) = c.tipo(&tipo).cloned() else { return ().into_any() };
        let fecha = { let x = f.fecha.get(); if x.is_empty() { util::iso(util::hoy()) } else { x } };
        let d = util::parse_fecha(&fecha).unwrap_or_else(util::hoy);
        let yo = f.yo.get_value();
        let ayud = if f.es("try_bu") { f.ayudantes.get() } else { vec![] };
        let veces = if f.es_try() { f.items().len() } else { 1 };
        let ids: Vec<i64> = std::iter::once(yo.id).chain(f.seleccion.get()).chain(ayud.iter().copied()).collect();
        let lineas = ids
            .into_iter()
            .filter_map(|id| c.por_id.get(&id).cloned())
            .map(|m| {
                let es_ayud = ayud.contains(&m.id);
                let suma: Vec<(String, String)> = t
                    .efectos
                    .iter()
                    .filter(|e| {
                        let rol_ok = if es_ayud {
                            e.rol == "ayudante"
                        } else {
                            e.rol == "todos" || (e.rol == "autor" && m.id == yo.id) || (e.rol == "acompanante" && m.id != yo.id)
                        };
                        rol_ok && c.registro_aplica(&e.registro, &m, &fecha)
                    })
                    .map(|e| {
                        let p = config::planilla(&e.registro);
                        let col = p.and_then(|p| p.columnas.iter().find(|x| x.clave == e.columna)).map(|x| x.nombre.to_string()).unwrap_or_else(|| e.columna.clone());
                        (col, p.map(|p| p.titulo.to_string()).unwrap_or_else(|| e.registro.clone()))
                    })
                    .collect();
                let detalle = if suma.is_empty() {
                    view! { <span class="tenue">"no suma en ninguna tabla"</span> }.into_any()
                } else {
                    let partes = suma
                        .into_iter()
                        .enumerate()
                        .map(|(i, (col, tit))| view! { {if i > 0 { ", " } else { "" }}{col}" "<span class="tenue">{format!("({tit})")}</span> })
                        .collect_view();
                    view! { {format!("+{veces} en ")}{partes} }.into_any()
                };
                view! { <li><strong>{format!("{} {}", m.grado(), m.nombre)}</strong>": "{detalle}</li> }
            })
            .collect_view();
        view! {
            <div class="dato-etiqueta" style="margin-bottom:4px">{format!("Se va a sumar en {} {}:", nombre_mes(d.month()), d.year())}</div>
            <ul>{lineas}</ul>
        }
        .into_any()
    };
    let yo_no_elite = {
        let (es_e, cmd) = (yo.es_elite(), yo.categoria == "comandantes");
        move || f.es_cap() && !es_e && !cmd
    };

    // ---------- envío
    let enviar = move |e: ev::SubmitEvent| {
        e.prevent_default();
        if f.enviando.get_untracked() {
            return;
        }
        let tipo = f.tipo.get_untracked();
        if tipo.is_empty() {
            aviso_error("Elegí qué actividad hiciste.");
            return;
        }
        let error = if f.con_informe() { f.falta_informe() } else { f.falta_staff() };
        if !error.is_empty() {
            aviso_error(error);
            return;
        }
        let items = f.items();
        let links: Vec<String> = items.iter().map(|x| f.est(&x.uid).link.trim().to_string()).collect();
        if f.con_informe() {
            if let Some(x) = items.iter().find(|x| !f.al_dia(x)) {
                aviso_error(format!(
                    "Primero generá el informe{} y pegalo en Discord.",
                    if items.len() > 1 { format!(" de {}", x.nombre) } else { String::new() }
                ));
                return;
            }
        }
        if links.iter().any(|l| !util::es_link_discord(l)) {
            aviso_error("El link tiene que ser un enlace de Discord (https://discord.com/…).");
            return;
        }
        if links.iter().collect::<HashSet<_>>().len() < links.len() {
            aviso_error("Cada try lleva su propio link: hay uno repetido.");
            return;
        }
        let esp = f.esp.get_untracked();
        if tipo == "try_esp" && esp.is_empty() {
            aviso_error("Elegí de qué especialización fue la try.");
            return;
        }
        let staff = limpia_txt(&f.staff.get_untracked());
        let hceu = f.hceu.get_untracked();
        let fecha = f.fecha.get_untracked();
        let ahora = util::ahora_es();
        let hora = format!("{:02}:{:02}", ahora.hour(), ahora.minute());
        let c = f.c();
        let nombre_tipo = c.nombre_tipo(&tipo);
        let individual = f.es_try();
        let args = if individual {
            let items_json: Vec<Value> = items
                .iter()
                .zip(&links)
                .map(|(x, l)| {
                    let mut res = json!({ "staff": staff, "hceu": hceu, "pasaron": [], "no_pasaron": [] });
                    res[x.lista] = json!([limpio(x)]);
                    json!({ "link": l, "notas": f.est(&x.uid).obs.trim(), "resultados": res })
                })
                .collect();
            json!({
                "p_tipo": tipo, "p_fecha": fecha, "p_hora": hora, "p_notas": "",
                "p_especializacion": if tipo == "try_esp" { Value::from(esp.clone()) } else { Value::Null },
                "p_items": items_json,
            })
        } else {
            let resultados = if tipo == "try_bu" {
                json!({
                    "staff": staff, "hceu": hceu,
                    "pasaron": f.lista_try(0).iter().map(limpio).collect::<Vec<_>>(),
                    "no_pasaron": f.lista_try(1).iter().map(limpio).collect::<Vec<_>>(),
                })
            } else if tipo == "minirol" || f.solo_link_hceu() {
                json!({ "staff": staff, "hceu": hceu })
            } else {
                let mut r = json!({
                    "staff": staff, "hceu": hceu, "lugar": limpia_txt(&f.lugar.get_untracked()),
                    "duracion": f.duracion_ok().unwrap_or(0), "consistio": f.consistio.get_untracked().trim(),
                });
                if f.es_entren() {
                    r["vip"] = json!(limpia_txt(&f.vip.get_untracked()));
                }
                r
            };
            // Mejora: la rama que elige un comandante en la Capacitación élite se guarda.
            let esp_envio = if f.elige_rama_cap() && !esp.is_empty() { Value::from(esp.clone()) } else { Value::Null };
            json!({
                "p_tipo": tipo, "p_fecha": fecha, "p_hora": hora,
                "p_link": links.first().cloned().unwrap_or_default(), "p_notas": "",
                "p_acompanantes": f.seleccion.get_untracked(),
                "p_especializacion": esp_envio,
                "p_ayudantes": if tipo == "try_bu" { f.ayudantes.get_untracked() } else { vec![] },
                "p_resultados": resultados,
            })
        };
        f.enviando.set(true);
        spawn_local(async move {
            let r: Result<String, Error> = if individual {
                rpc::<Vec<Actividad>>("registrar_trys", args).await.map(|n| {
                    if n.len() == 1 {
                        format!("Actividad registrada: {nombre_tipo}.")
                    } else {
                        format!("Se registraron {} actividades: {nombre_tipo}.", n.len())
                    }
                })
            } else {
                rpc::<Actividad>("registrar_actividad", args).await.map(|a| {
                    let n = a.participantes.len() as i64;
                    let a_bu = if a.tipo == "try_bu" {
                        a.resultados
                            .as_ref()
                            .and_then(|r| r.get("pasaron"))
                            .and_then(|p| p.as_array())
                            .map(|l| l.iter().filter(|x| x.get("nuevo").and_then(|v| v.as_bool()).unwrap_or(false)).count())
                            .unwrap_or(0) as i64
                    } else {
                        0
                    };
                    format!(
                        "Actividad registrada: {nombre_tipo}. Se sumó a {n} participante{}.{}",
                        if n == 1 { "" } else { "s" },
                        if a_bu > 0 { format!(" {} a Actividad BU.", plural(a_bu, "persona agregada", "personas agregadas")) } else { String::new() }
                    )
                })
            };
            match r {
                Ok(msg) => {
                    aviso(msg);
                    // Formulario limpio (vuelve a Entrenamiento 21st) y lista lateral al día.
                    refrescar.try_update(|v| *v += 1);
                    ronda.try_update(|v| *v += 1);
                }
                Err(e) => {
                    mensaje_error(&e, &fecha);
                    f.enviando.try_set(false);
                }
            }
        });
    };

    let icono = config::svg_icono("actividad", "✚");
    let titulo_yo = format!("{} {}", yo.grado(), yo.nombre);
    view! {
        <header class="nom-cabecera"><span class="nom-icono" inner_html=icono></span>
            <div><h2>"Registrar actividad"</h2><p>"Cargás como "<strong>{titulo_yo}</strong></p></div></header>
        <form id="form-act" on:submit=enviar
            on:input=move |_| f.nota_extra.set(None) on:change=move |_| f.nota_extra.set(None)>
            <div class="campo"><span>"¿Qué actividad hiciste?"</span>
                <div class="tipos-act" id="tipos-act" role="radiogroup" aria-label="Tipo de actividad">{botones}</div>
            </div>
            <div class="campo"><span>"Fecha"</span>
                <div class="fecha-act"><SelectorFecha valor=f.fecha min=Some(min_fecha) max=Some(hoy_iso)/></div>
            </div>
            <div class="fila-campos" id="fila-try" hidden=move || !f.rama()>
                <label class="campo" id="campo-esp" hidden=move || !f.rama()>
                    <span>"Especialización "<small class="tenue" id="ayuda-esp">
                        {move || if f.es("try_esp") && !f.yo_cmd() && !f.mi_esp().is_empty() { "(solo la de tu élite)" } else { "" }}
                    </small></span>
                    <select name="especializacion" required=move || f.rama() disabled=move || f.es("try_esp") && !f.elige_libre()
                        on:change=move |e| f.esp.set(valor(&e))>
                        <option value="" prop:selected=move || f.esp.with(|x| x.is_empty())>"— Elegir —"</option>
                        {ESPECIALIZACIONES.iter().map(|&(k, n)| view! {
                            <option value=k prop:selected=move || f.esp.with(|x| x == k)>{n}</option>
                        }).collect_view()}
                    </select>
                </label>
            </div>
            <div class="campo" id="campo-staff" hidden=move || f.tipo.with(|t| t.is_empty())>
                <span>"Staff "<small class="tenue" id="ayuda-staff">
                    {move || if f.en(&TIPOS_CON_HCEU) { "(obligatorio, salvo que marques HCEU)" } else { "(obligatorio)" }}
                </small></span>
                <div class="staff-fila">
                    <input name="staff" class="entrada" maxlength="120" placeholder="Nombre del staff" autocomplete="off" aria-label="Staff"
                        prop:value=move || f.staff.get() on:input=move |e| f.staff.set(valor(&e))/>
                    <label class="interruptor chico staff-hceu" id="lbl-hceu" hidden=move || !f.en(&TIPOS_CON_HCEU)>
                        <input type="checkbox" name="hceu" prop:checked=move || f.hceu.get() on:change=move |e| f.hceu.set(tildado(&e))/>" Con HCEU"
                    </label>
                </div>
            </div>
            <div id="campos-informe" hidden=move || !f.con_datos()>
                <div class="fila-campos">
                    <label class="campo"><span>"Lugar"</span>
                        <input name="lugar" maxlength="80" placeholder="Ej: Umbara" autocomplete="off" required=move || f.con_datos()
                            prop:value=move || f.lugar.get() on:input=move |e| f.lugar.set(valor(&e))/></label>
                    <label class="campo"><span>"Duración (minutos)"</span>
                        <input name="duracion" type="number" min="1" max="720" step="1" placeholder="Ej: 70" required=move || f.con_datos()
                            prop:value=move || f.duracion.get() on:input=move |e| f.duracion.set(valor(&e))/></label>
                </div>
                <label class="campo"><span>"¿En qué consistió?"</span>
                    <textarea name="consistio" maxlength="2000" rows="3" placeholder="Ej: Avanzada y abordaje con objetivos secundarios" required=move || f.con_datos()
                        prop:value=move || f.consistio.get() on:input=move |e| f.consistio.set(valor(&e))></textarea></label>
                <label class="campo" id="campo-vip" hidden=move || !f.es_entren()>
                    <span>"Ayudante (VIP) "<small class="tenue">"(opcional, si hubo)"</small></span>
                    <input name="vip" maxlength="120" autocomplete="off" prop:value=move || f.vip.get() on:input=move |e| f.vip.set(valor(&e))/></label>
            </div>
            <div class="campo" id="campo-acomp" hidden=move || f.es_try()>
                <span><span id="titulo-acomp">{move || if f.es("try_bu") {
                    "¿Con quién la organizaste? (co-organizador)"
                } else if f.es("ent_bu") {
                    "¿Con quién lo diste? (co-entrenador)"
                } else {
                    "¿Con quién la hiciste?"
                }}</span>" "<small class="tenue" id="limite-acomp">{move || {
                    let max = f.max_acomp();
                    if f.es_cap() { format!("(opcional · hasta {max} élites más)") } else { format!("(opcional · hasta {max} persona{} más)", if max == 1 { "" } else { "s" }) }
                }}</small></span>
                <div class="selector-acomp" id="selector-acomp" on:click=move |_| enfocar_acomp()>
                    <div class="chips-acomp" id="chips-acomp">{chips_acomp}</div>
                    <input id="buscar-acomp" placeholder="Escribí un nombre, rango o Discord…" autocomplete="off" role="combobox"
                        aria-expanded=move || f.res_abierto.get().to_string() aria-controls="resultados-acomp" node_ref=input_acomp
                        prop:value=move || f.buscar.get()
                        on:input=move |e| { f.buscar.set(valor(&e)); f.marcado.set(0); f.res_abierto.set(true); }
                        on:focus=move |_| f.res_abierto.set(true)
                        on:blur=move |_| spawn_local(async move {
                            gloo_timers::future::TimeoutFuture::new(120).await;
                            f.res_abierto.try_set(false);
                        })
                        on:keydown=teclas_acomp/>
                </div>
                <div class="resultados-acomp" id="resultados-acomp" role="listbox" hidden=move || !f.res_abierto.get() node_ref=caja_res>{resultados}</div>
            </div>
            <div class="campo" id="campo-ayud" hidden=move || !f.es("try_bu")>
                <span>"Ayudantes de la try "<small class="tenue">"(oficiales y suboficiales que ayudaron a organizarla · opcional)"</small></span>
                <div class="selector-acomp" id="selector-ayud">
                    <div class="chips-acomp" id="chips-ayud">{chips_ayud}</div>
                    <input id="buscar-ayud" list="lista-ayud" placeholder="Escribí un nombre y elegilo de la lista…" autocomplete="off"
                        prop:value=move || f.buscar_ayud.get()
                        on:input=move |e| { f.buscar_ayud.set(valor(&e)); agregar_ayudante(false); }
                        on:keydown=move |e: ev::KeyboardEvent| if e.key() == "Enter" { e.prevent_default(); agregar_ayudante(true); }/>
                </div>
                <datalist id="lista-ayud">
                    {move || candidatos_ayud().into_iter().map(|m| view! { <option value=format!("{} {}", m.grado(), m.nombre)></option> }).collect_view()}
                </datalist>
            </div>
            <div class="try-res" id="campo-try" hidden=move || f.modo.get().is_empty()>
                <div class="try-cols" id="try-cols">{columnas_try}</div>
                <p class="try-nota" id="nota-try">{nota_try}</p>
            </div>
            <div class="campo"><span id="titulo-link">{titulo_link}</span>
                <div class="links-informe" id="links-informe">
                    <For each=move || f.items() key=|x| x.uid.clone() let:x>
                        {link_item(f, x.uid.clone())}
                    </For>
                </div>
                <p class="try-nota" id="nota-informe">{nota_informe}</p>
                <textarea id="texto-informe" class="entrada mono" readonly rows="9" aria-label="Informe" node_ref=f.ta
                    hidden=move || f.respaldo.with(|r| r.is_none()) || !listos().into_iter().any(|x| x)
                    prop:value=move || f.respaldo.get().unwrap_or_default()></textarea>
            </div>
            <div class="vista-previa" id="vista-previa">{vista_previa}</div>
            <div class="aviso-act" id="aviso-act">
                {move || if yo_no_elite() { "Para registrar una Capacitación élite tenés que tener una élite asignada en el sistema." } else { "" }}
            </div>
            <button class="btn primario btn-ancho" id="btn-enviar-act" disabled=move || yo_no_elite() || f.enviando.get()>"Enviar actividad"</button>
        </form>
    }
}

/// Una de las dos listas del resultado de la try (Ingresaron / No ingresaron).
fn lista_try_vista(f: F, modo: &'static str, k: usize) -> impl IntoView {
    let (clave, titulo) = if k == 0 { ("pasaron", "Ingresaron") } else { ("no_pasaron", "No ingresaron") };
    let campos = html_try(modo, k);
    let clase_fila = format!("try-fila {modo}{}", if campos.len() == 1 { " solo" } else { "" });
    let chips = move || {
        f.res_try.with(|r| {
            r[k].iter()
                .enumerate()
                .map(|(i, x)| {
                    let grado = (!x.grado.is_empty()).then(|| view! { <strong>{x.grado.clone()}</strong>" " });
                    let discord = (!x.discord.is_empty()).then(|| view! { " "<small>{x.discord.clone()}</small> });
                    view! {
                        <span class="chip-acomp">{grado}{x.nombre.clone()}{discord}
                            <button type="button" aria-label=format!("Quitar a {}", x.nombre)
                                on:click=move |_| f.res_try.update(|r| if i < r[k].len() { r[k].remove(i); })>"×"</button>
                        </span>
                    }
                })
                .collect_view()
        })
    };
    let fila_de = |e: &web_sys::Event| {
        e.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()).and_then(|el| el.closest(".try-fila").ok().flatten())
    };
    let campos_v = campos
        .iter()
        .map(|c| match *c {
            "grado" => view! {
                <select class="entrada" data-c="grado" aria-label="Rango" on:change=move |e| f.filas.update(|x| x[k].grado = valor(&e))>
                    <option value="" prop:selected=move || f.filas.with(|x| x[k].grado.is_empty())>"Rango"</option>
                    {RANGOS_LEGION.iter().map(|&g| view! {
                        <option value=g prop:selected=move || f.filas.with(|x| x[k].grado == g)>{g}</option>
                    }).collect_view()}
                </select>
            }
            .into_any(),
            "nombre" => view! {
                <input class="entrada" data-c="nombre" maxlength="60" placeholder="Nombre" autocomplete="off" aria-label="Nombre"
                    prop:value=move || f.filas.with(|x| x[k].nombre.clone()) on:input=move |e| f.filas.update(|x| x[k].nombre = valor(&e))/>
            }
            .into_any(),
            "discord" | "discordObl" => {
                let ph = if *c == "discord" { "Discord (opcional)" } else { "Discord" };
                view! {
                    <input class="entrada" data-c="discord" maxlength="60" placeholder=ph autocomplete="off" aria-label="Discord"
                        prop:value=move || f.filas.with(|x| x[k].discord.clone()) on:input=move |e| f.filas.update(|x| x[k].discord = valor(&e))/>
                }
                .into_any()
            }
            _ => view! { <span class="try-fijo" title="En la Try 21st el rango es siempre Soldado">"SDO"</span> }.into_any(),
        })
        .collect_view();
    view! {
        <div class=format!("try-lista {clave}") data-lista=clave>
            <div class="try-cab"><i></i>{titulo}</div>
            <div class="try-chips" hidden=move || f.res_try.with(|r| r[k].is_empty())>{chips}</div>
            <div class=clase_fila on:keydown=move |e: ev::KeyboardEvent| {
                let en_campo = e.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()).map(|el| el.has_attribute("data-c")).unwrap_or(false);
                if e.key() == "Enter" && en_campo {
                    e.prevent_default();
                    f.agregar_try(k, fila_de(&e));
                }
            }>
                {campos_v}
                <button type="button" class="btn chico" data-mas="" aria-label="Agregar" title="Agregar"
                    on:click=move |e: ev::MouseEvent| f.agregar_try(k, fila_de(&e))>"+"</button>
            </div>
        </div>
    }
}

/// Bloque de un informe: observación (trys individuales), link, "Generar informe" e "Ir al canal".
fn link_item(f: F, uid: String) -> impl IntoView {
    let su = StoredValue::new(uid.clone());
    let item = move || su.with_value(|u| f.items().into_iter().find(|x| &x.uid == u));
    let listo = Memo::new(move |_| f.con_informe() && item().map(|p| f.al_dia(&p)).unwrap_or(false));
    let falta = Memo::new(move |_| if f.con_informe() { f.falta_informe() } else { String::new() });
    let solo_lectura = move || f.con_informe() && !listo.get();
    let (u1, u2, u3, u4) = (uid.clone(), uid.clone(), uid.clone(), uid.clone());
    let quien = move || {
        let items = f.items();
        if items.len() < 2 {
            String::new()
        } else {
            items.iter().find(|x| x.uid == u1).map(|x| format!("{} {}", x.grado, x.nombre).trim().to_string()).unwrap_or_default()
        }
    };
    let obs = move || {
        let (a, b) = (u2.clone(), u2.clone());
        f.es_try().then(|| {
            view! {
                <label class="link-sub"><span>"Observación o aclaración "<small class="tenue">"(opcional · va al final del informe)"</small></span>
                    <input data-obs="" maxlength="500" class="entrada" placeholder="Ej: 1 strike / Sin strikes" aria-label="Observación o aclaración"
                        prop:value=move || f.est(&a).obs on:input=move |e| { let v = valor(&e); f.inf.update(|m| m.entry(b.clone()).or_default().obs = v); }/>
                </label>
                <span class="link-sub"><span>"Link del informe en Discord "<small class="tenue">"(se habilita al generar el informe)"</small></span></span>
            }
        })
    };
    let generar = move |_| {
        let Some(p) = item() else { return };
        let txt = f.texto_informe(&p);
        f.inf.update(|m| m.entry(p.uid.clone()).or_default().informe = txt.clone());
        let nombre = p.nombre.clone();
        let con_canal = untrack(|| f.canal()).is_some();
        spawn_local(async move {
            if copiar_texto(&txt).await {
                aviso(format!(
                    "Informe{} copiado. {} con Ctrl+V.",
                    if nombre.is_empty() { String::new() } else { format!(" de {nombre}") },
                    if con_canal { "Tocá \"Ir al canal de Discord\" y pegalo" } else { "Pegalo en su canal de Discord" }
                ));
                f.respaldo.try_set(None);
                f.nota_extra.try_set(None);
            } else {
                f.respaldo.try_set(Some(txt));
                f.nota_extra.try_set(Some("No se pudo copiar solo: copialo de acá, pegalo en Discord y poné arriba el enlace del mensaje.".into()));
                gloo_timers::future::TimeoutFuture::new(0).await;
                if let Some(t) = f.ta.try_get_untracked().flatten() {
                    t.select();
                }
            }
        });
    };
    view! {
        <div class="link-informe" data-uid=u4>
            <span class="link-quien" hidden=move || f.items().len() < 2>{quien}</span>
            {obs}
            <input type="url" data-link="" required class="mono" aria-label="Link del informe en Discord"
                readonly=solo_lectura class:bloqueado=solo_lectura
                placeholder=move || if solo_lectura() { "Primero generá el informe" } else { "https://discord.com/channels/…" }
                prop:value=move || f.est(&u3).link
                on:input=move |e| { let v = valor(&e); f.inf.update(|m| m.entry(uid.clone()).or_default().link = v.trim().to_string()); }/>
            <button type="button" class="btn" data-generar="" hidden=move || !f.con_informe() disabled=move || !falta.get().is_empty()
                class:primario=move || falta.get().is_empty() && !listo.get() on:click=generar>
                {move || if listo.get() { "Copiar de nuevo" } else { "Generar informe" }}
            </button>
            <a class="btn primario" data-canal="" href=move || f.canal() target="_blank" rel="noopener" hidden=move || !listo.get() || f.canal().is_none()>"Ir al canal de Discord"</a>
        </div>
    }
}

// ------------------------------------------------------------------ tus últimas actividades

#[component]
fn MisActividades(ctx: Arc<Ctx>, refrescar: RwSignal<u32>) -> impl IntoView {
    let a = app();
    let mi = ctx.yo.as_ref().map(|m| m.id).unwrap_or(0);
    let mi_perfil = a.mi_perfil_id();
    let anula_siempre = a.es_admin() || ctx.yo.as_ref().map(|m| m.categoria == "comandantes").unwrap_or(false);
    let ctx = StoredValue::new(ctx);
    let mias: RwSignal<Option<Vec<Actividad>>> = RwSignal::new(None);
    let tick = RwSignal::new(0u32);
    // Solo las 4 que se muestran (las anuladas y rechazadas no).
    let cargar = move || {
        spawn_local(async move {
            let r = de("actividades")
                .select("*")
                .contiene("participantes", &[mi])
                .eq("anulada", false)
                .order("creado_en", false)
                .order("id", false)
                .limit(4)
                .get::<Actividad>()
                .await;
            match r {
                Ok(l) => {
                    mias.try_set(Some(l));
                }
                Err(e) => {
                    if mias.try_get_untracked().flatten().is_none() {
                        fallo(&e);
                        mias.try_set(Some(vec![]));
                    }
                }
            }
        })
    };
    Effect::new(move |_| {
        refrescar.track();
        cargar();
    });
    suscribir_vista(&["actividades"], cargar);
    if let Ok(h) = set_interval_with_handle(move || { tick.try_update(|t| *t += 1); }, std::time::Duration::from_secs(20)) {
        on_cleanup(move || h.clear());
    }

    let anular = move |act: Actividad| {
        spawn_local(async move {
            let c = ctx.get_value();
            let n = act.participantes.len() as i64;
            let msg = format!(
                "Se va a anular \"{}\" del {} y se descuenta de las tablas de {}.",
                c.nombre_tipo(&act.tipo),
                util::fecha_corta_str(&act.fecha),
                plural(n, "participante", "participantes")
            );
            if !confirmar("Anular actividad", &msg, "Anular").await {
                return;
            }
            match api::anular_actividad(act.id).await {
                Ok(()) => aviso("Actividad anulada y descontada."),
                Err(e) => mensaje_error(&e, &act.fecha),
            }
            cargar();
        });
    };

    move || {
        tick.track();
        let Some(lista) = mias.get() else { return view! { <div class="vacio-chico">"Cargando…"</div> }.into_any() };
        if lista.is_empty() {
            return view! { <div class="vacio-chico">"Todavía no tenés actividades cargadas."</div> }.into_any();
        }
        let c = ctx.get_value();
        lista
            .into_iter()
            .map(|act| {
                let mia = act.autor_perfil.as_deref() == Some(mi_perfil.as_str());
                let min = if act.anulada || !mia { 0.0 } else { (MINUTOS_ANULAR as f64 - util::minutos_desde(&act.creado_en)).max(0.0) };
                let con: Vec<String> = act.participantes.iter().filter(|id| **id != mi).map(|id| c.etiqueta(*id)).collect();
                let tipo = format!(
                    "{}{}",
                    c.nombre_tipo(&act.tipo),
                    act.especializacion.as_deref().filter(|e| !e.is_empty()).map(|e| format!(" · {}", nombre_esp(e).unwrap_or(e))).unwrap_or_default()
                );
                let cuando = format!("{}{}", util::fecha_corta_str(&act.fecha), if act.hora.is_empty() { String::new() } else { format!(" · {}", act.hora) });
                let pasaron = texto_resultado(act.resultados.as_ref().and_then(|r| r.get("pasaron")));
                let no_pasaron = texto_resultado(act.resultados.as_ref().and_then(|r| r.get("no_pasaron")));
                let link = util::url_segura(&act.link).then(|| act.link.clone());
                let estado = if min > 0.0 {
                    let t = if min < 1.0 { "menos de 1 min más".to_string() } else { format!("{} min más", min.ceil() as i64) };
                    view! { <span class="mia-tiempo">{format!("Podés anularla {t}")}</span> }.into_any()
                } else if !mia {
                    let autor = act.autor_miembro.map(|id| c.etiqueta(id)).unwrap_or_default();
                    view! { <span class="tenue">{format!("La cargó {autor}")}</span> }.into_any()
                } else {
                    ().into_any()
                };
                let boton = (min > 0.0 || anula_siempre).then(|| {
                    let act2 = act.clone();
                    view! { <button class="btn chico peligro" on:click=move |_| anular(act2.clone())>"Anular"</button> }
                });
                view! {
                    <div class="mia" style=format!("--c:{}", color_tipo_act(&act.tipo))>
                        <div class="mia-cab"><strong>{tipo}</strong><span class="tenue">{cuando}</span></div>
                        {(!con.is_empty()).then(|| view! { <div class="mia-con">{format!("Con {}", con.join(", "))}</div> })}
                        {(!pasaron.is_empty()).then(|| view! { <div class="mia-con">{format!("Ingresaron: {pasaron}")}</div> })}
                        {(!no_pasaron.is_empty()).then(|| view! { <div class="mia-con">{format!("No ingresaron: {no_pasaron}")}</div> })}
                        <div class="mia-pie"><a href=link target="_blank" rel="noopener noreferrer">"Informe ↗"</a>{estado}{boton}</div>
                    </div>
                }
            })
            .collect_view()
            .into_any()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn textos() {
        assert_eq!(texto_duracion(70), "1 hora y 10 minutos");
        assert_eq!(texto_duracion(45), "45 minutos");
        assert_eq!(texto_duracion(120), "2 horas");
        assert_eq!(limpia_txt("  a `b`   c "), "a b c");
        let m = Miembro { nombre: "Pepe".into(), grado: Some("SGT".into()), discord_id: Some("@123456789012345678".into()), ..Default::default() };
        assert_eq!(mencion(&m), "<@123456789012345678>");
        let m2 = Miembro { discord_id: Some("pepe".into()), ..m.clone() };
        assert_eq!(mencion(&m2), "@pepe");
        let m3 = Miembro { discord_id: None, ..m };
        assert_eq!(mencion(&m3), "SGT Pepe");
        let r = serde_json::json!([{ "grado": "SDO", "nombre": "Juan", "discord": "jj" }, { "nombre": "Ana" }]);
        assert_eq!(texto_resultado(Some(&r)), "SDO Juan (DS: jj), Ana");
    }
}
