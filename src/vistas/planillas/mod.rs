//! Planillas de actividad (Oficiales, Suboficiales, Élites, BU): la hoja mensual genérica.
//!
//! - `hoja`: modo Planilla (la hoja tipo Excel, solo la edita el Administrador Web).
//! - `vista`: modo Vista (lectura, búsqueda, orden por columna y carga rápida de la BU).
//! - `nombres` / `peticiones` / `info`: lo propio de la Blackout Unit.
//! - `insignia`: marca de inactividad; `anchos`: ancho automático de columnas; `orden`: modo orden (arrastrar).
//!
//! Mejoras respecto del original (spec C §11):
//! - Lecturas paginadas (sin perder celdas pasadas las 1000 filas).
//! - Editar un valor ya no manda `bloqueado` (no desbloquea a escondidas una celda que otro bloqueó).
//! - Bloquear/desbloquear el mes es un UPDATE por lote, no un upsert de todas las celdas.
//! - Tiempo real por deltas: un cambio de celda de la hoja se aplica en el lugar, sin recargar todo.
//! - "Miembros actuales" cuenta a los de hoy; "Quitar" de la BU pide confirmación si borra números.
//! - Mes/año recordados por planilla (no compartidos entre todas) y reflejados en la URL.
//! - Fechas en hora de España sincronizada con el servidor; links de peticiones validados (sin `javascript:`).
#![warn(dead_code)]

mod anchos;
pub(crate) mod datos;
mod hoja;
pub(crate) mod info;
pub(crate) mod insignia;
mod nombres;
mod orden;
mod peticiones;
mod vista;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::Datelike;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::Value;

use crate::config::{self, Columna, Planilla as ConfPlanilla, TipoCol, ValorCalc};
use crate::estado::{app, Ruta};
use crate::modelos::{miembro_en_fecha, Inactividad, Miembro, Registro};
use crate::sb::realtime;
use crate::ui::{aviso, aviso_error, confirmar, fallo, valor};
use crate::util::{self, nombre_mes, MESES};

use datos::COL_PLANTEL;
pub(crate) use insignia::{fecha_es, MenuInact};

// ------------------------------------------------------------------ utilidades compartidas

/// Grupos de rango de la BU (el rango no se muestra, pero cada grupo tiene su tono).
pub(crate) fn grupo_rango_bu(grado: &str) -> &'static str {
    match util::categoria_de_rango(grado) {
        Some("comandantes") => "cmd",
        Some("oficiales") => "ofi",
        Some("suboficiales") => "sub",
        _ => "tropa",
    }
}
pub(crate) fn titulo_grupo_bu(g: &str) -> &'static str {
    match g {
        "cmd" => "Comandancia",
        "ofi" => "Oficiales",
        "sub" => "Suboficiales",
        _ => "Tropa",
    }
}
pub(crate) const CELDAS_RAPIDAS_BU: [&str; 3] = ["act_check", "inactividad", "expulsion"];
pub(crate) const COLS_INACTIVIDAD: [&str; 2] = ["aclaraciones", "inactividad"];
pub(crate) const GRADOS_TROPA: [&str; 7] = ["SDO", "SDO2", "SDO1", "CBO", "CBO2", "CBO1", "CBOM"];

pub(crate) fn es_grado_tropa(g: &str) -> bool {
    GRADOS_TROPA.iter().any(|x| util::norm_rango(x) == util::norm_rango(g))
}

/// Reemplaza la URL sin navegar (no vuelve a dibujar la vista).
pub(crate) fn reemplazar_url(hash: &str) {
    if let Ok(h) = util::window().history() {
        let _ = h.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(hash));
    }
}

/// Espera a que el navegador dibuje (para medir o enfocar algo recién creado).
pub(crate) async fn tras_dibujar() {
    gloo_timers::future::TimeoutFuture::new(0).await;
}

pub(crate) fn hoy_am() -> (i32, u32) {
    let h = util::hoy();
    (h.year(), h.month())
}

// ------------------------------------------------------------------ estado de la hoja

/// (miembro, índice de la columna en la config).
pub(crate) type Clave = (i64, usize);
/// Valores calculados de una fila (None en las columnas que no son calculadas).
pub(crate) type CalcFila = Vec<Option<ValorCalc>>;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Datos {
    pub anio: i32,
    pub mes: u32,
    /// Filas de la hoja (cada uno con el rango/élite que tenía ese mes).
    pub filas: Arc<Vec<Miembro>>,
    /// Legión + tropas con el rango del mes (para el modal de nombres).
    pub personas: Arc<Vec<Miembro>>,
    /// Legión + tropas como están hoy (miembros actuales, peticiones).
    pub personas_hoy: Arc<Vec<Miembro>>,
    /// Avisos de inactividad que cuentan, por miembro.
    pub inact: Arc<HashMap<i64, Vec<Inactividad>>>,
    /// El mes no tiene planilla propia y muestra los nombres de este otro.
    pub heredado: Option<(i32, u32)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Edicion {
    pub f: usize,
    pub c: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct Ctx {
    pub p: &'static ConfPlanilla,
    pub anio: RwSignal<i32>,
    pub mes: RwSignal<u32>,
    pub datos: RwSignal<Option<Datos>>,
    pub celdas: RwSignal<HashMap<Clave, Registro>>,
    pub cargando: RwSignal<bool>,
    pub error: RwSignal<Option<String>>,
    /// Modo Vista (true) o Planilla (false).
    pub ver: RwSignal<bool>,
    pub sel: RwSignal<(usize, usize)>,
    pub editando: RwSignal<Option<Edicion>>,
    pub texto_ed: RwSignal<String>,
    pub estado_guardado: RwSignal<String>,
    pub busqueda: RwSignal<String>,
    /// Orden de la Vista: (id de columna, 1 | -1).
    pub orden: RwSignal<Option<(String, i32)>>,
    pub menu: RwSignal<Option<MenuInact>>,
    pub actuales_bu: RwSignal<String>,
    pub generacion: StoredValue<u64>,
    pub recarga: StoredValue<u64>,
}

impl Ctx {
    pub fn es_bu(&self) -> bool {
        self.p.id == "bu"
    }
    pub fn cols(&self) -> &'static [Columna] {
        self.p.columnas
    }
    /// Puede editar la planilla a mano (solo el Administrador Web).
    pub fn editable(&self) -> bool {
        app().puede_editar_seccion(self.p.id)
    }
    /// Carga rápida de la BU (Oficial en adelante).
    pub fn edita_rapido(&self) -> bool {
        let a = app();
        self.es_bu() && (a.mi_rango() >= 4 || a.es_admin())
    }
    pub fn nombre_hoja(&self) -> String {
        format!("{} {}", nombre_mes(self.mes.try_get_untracked().unwrap_or(1)), self.anio.try_get_untracked().unwrap_or_default())
    }
    pub fn filas(&self) -> Arc<Vec<Miembro>> {
        self.datos.try_with_untracked(|d| d.as_ref().map(|d| d.filas.clone())).flatten().unwrap_or_default()
    }
    pub fn fila(&self, f: usize) -> Option<Miembro> {
        self.datos.try_with_untracked(|d| d.as_ref().and_then(|d| d.filas.get(f).cloned())).flatten()
    }
    pub fn n_filas(&self) -> usize {
        self.datos.try_with_untracked(|d| d.as_ref().map(|d| d.filas.len()).unwrap_or(0)).unwrap_or(0)
    }
    pub fn reg_untracked(&self, mid: i64, c: usize) -> Option<Registro> {
        self.celdas.try_with_untracked(|m| m.get(&(mid, c)).cloned()).flatten()
    }
    pub fn col_inact(&self) -> Option<usize> {
        self.cols().iter().position(|c| COLS_INACTIVIDAD.contains(&c.clave))
    }
    pub fn inact_de(&self, mid: i64) -> Vec<Inactividad> {
        self.datos.try_with_untracked(|d| d.as_ref().and_then(|d| d.inact.get(&mid).cloned())).flatten().unwrap_or_default()
    }
}

pub(crate) fn es_num(c: &Columna) -> bool {
    c.tipo == TipoCol::Numero || (c.tipo == TipoCol::Calculada && c.numerica)
}

/// Valores calculados de una fila.
pub(crate) fn calcular_fila(p: &ConfPlanilla, m: &Miembro, celdas: &HashMap<Clave, Registro>) -> CalcFila {
    let v = |k: &str| {
        p.columnas
            .iter()
            .position(|c| c.clave == k)
            .and_then(|i| celdas.get(&(m.id, i)))
            .and_then(|r| r.valor.as_deref())
            .map(util::numero)
            .unwrap_or(0.0)
    };
    p.columnas
        .iter()
        .map(|c| {
            (c.tipo == TipoCol::Calculada)
                .then(|| config::calcular(p.id, c.clave, &v, m.grado(), &m.categoria, m.elite()).unwrap_or(ValorCalc::Texto(String::new())))
        })
        .collect()
}

pub(crate) fn texto_calc(v: &Option<ValorCalc>) -> String {
    match v {
        Some(ValorCalc::Numero(n)) => util::formato_num(*n),
        Some(ValorCalc::Texto(s)) => s.clone(),
        None => String::new(),
    }
}

pub(crate) fn valor_fijo(m: &Miembro) -> String {
    m.fecha_ingreso.as_deref().map(fecha_es).unwrap_or_default()
}

fn ordenar_filas(p: &ConfPlanilla, lista: &mut [Miembro]) {
    let orden_sec: Vec<&str> = p.secciones.iter().flat_map(|s| s.valores.iter().copied()).collect();
    let pos = |e: &str| orden_sec.iter().position(|x| *x == e).map(|i| i as i64).unwrap_or(-1);
    lista.sort_by(|a, b| {
        if !orden_sec.is_empty() {
            let d = pos(a.elite()).cmp(&pos(b.elite()));
            if d != std::cmp::Ordering::Equal {
                return d;
            }
        }
        crate::modelos::comparar_rango(a, b)
    });
}

// ------------------------------------------------------------------ carga

async fn armar(p: &'static ConfPlanilla, anio: i32, mes: u32) -> crate::api::R<(Datos, HashMap<Clave, Registro>)> {
    let (ini, fin) = util::limites_mes(anio, mes);
    let (desde, hasta) = (util::iso(ini), util::iso(fin));
    let (personas, regs, avisos, historial) = futures::join!(
        crate::api::listar_personas(),
        datos::listar_registros(p.id, anio, mes),
        datos::inactividades_entre(&desde, &hasta),
        crate::api::listar_historial_rangos()
    );
    let personas_hoy = personas?;
    let regs = regs?;
    let avisos = avisos.unwrap_or_default();
    let historial = historial.unwrap_or_default();
    // Cada uno con el rango y la categoría que tenía ese mes (un ascenso rige desde el mes siguiente).
    let miembros: Vec<Miembro> =
        personas_hoy.iter().map(|m| if m.tropa { m.clone() } else { miembro_en_fecha(m, &historial, &desde) }).collect();

    let mut inact: HashMap<i64, Vec<Inactividad>> = HashMap::new();
    for x in avisos.into_iter().filter(|x| !x.anulada && !x.cancelada) {
        inact.entry(x.miembro_id).or_default().push(x);
    }
    let mut celdas = HashMap::new();
    let mut plantel: HashMap<i64, String> = HashMap::new();
    let mut con_datos: HashSet<i64> = HashSet::new();
    for r in regs {
        if r.columna == COL_PLANTEL {
            if let Some(v) = &r.valor {
                plantel.insert(r.miembro_id, v.clone());
            }
            continue;
        }
        if r.valor.as_deref().map(|v| !v.is_empty()).unwrap_or(false) {
            con_datos.insert(r.miembro_id);
        }
        if let Some(i) = p.columnas.iter().position(|c| c.clave == r.columna) {
            celdas.insert((r.miembro_id, i), r);
        }
    }
    let (ha, hm) = hoy_am();
    let actual = ha * 100 + hm as i32;
    let k = anio * 100 + mes as i32;
    let actual_o_futuro = k >= actual;
    // BU: el mes actual y los que vienen, si todavía no tienen lista propia, usan la última cargada.
    let mut heredado = None;
    let mut ids_her: HashSet<i64> = HashSet::new();
    if p.plantel && plantel.is_empty() && actual_o_futuro {
        if let Ok(Some((a, m, ids))) = datos::plantel_anterior(p.id, anio, mes).await {
            if !ids.is_empty() {
                heredado = Some((a, m));
                ids_her = ids.into_iter().collect();
            }
        }
    }
    // Dados de baja: figuran hasta el mes anterior a su baja_desde (inclusive el mes en que se los dio de baja).
    let vigente = |m: &Miembro| m.activo || m.baja_desde.as_deref().map(|b| !b.is_empty() && b > desde.as_str()).unwrap_or(false);
    let filtro = |m: &Miembro| !p.solo_elites || m.es_elite();
    let mut filas: Vec<Miembro> = miembros
        .iter()
        .filter(|m| {
            if !plantel.is_empty() {
                plantel.contains_key(&m.id) || con_datos.contains(&m.id)
            } else if heredado.is_some() {
                (ids_her.contains(&m.id) && vigente(m)) || con_datos.contains(&m.id)
            } else if p.plantel {
                con_datos.contains(&m.id)
            } else {
                (vigente(m) && p.incluye.contains(&m.categoria.as_str()) && filtro(m)) || con_datos.contains(&m.id)
            }
        })
        .map(|m| {
            let mut m = m.clone();
            if !m.activo && !actual_o_futuro && vigente(&m) {
                m.activo = true; // en los meses en que todavía estaba, sin gris
            }
            if let (Some(v), false) = (plantel.get(&m.id), actual_o_futuro) {
                let (g, e) = v.split_once('/').unwrap_or((v.as_str(), ""));
                let e = e.split('/').next().unwrap_or("");
                if !g.is_empty() {
                    m.grado = Some(g.to_string());
                }
                if !e.is_empty() {
                    m.elite = Some(e.to_string());
                }
                m.activo = true;
            }
            m
        })
        .collect();
    ordenar_filas(p, &mut filas);
    Ok((
        Datos {
            anio,
            mes,
            filas: Arc::new(filas),
            personas: Arc::new(miembros),
            personas_hoy: Arc::new(personas_hoy),
            inact: Arc::new(inact),
            heredado,
        },
        celdas,
    ))
}

/// Carga (o recarga) la hoja del mes elegido. `silencioso` = sin "Cargando…" (tiempo real, después de un cambio).
pub(crate) async fn cargar(ctx: Ctx, silencioso: bool) {
    let Some(gen) = ctx.generacion.try_get_value().map(|g| g + 1) else { return };
    ctx.generacion.set_value(gen);
    let (Some(anio), Some(mes)) = (ctx.anio.try_get_untracked(), ctx.mes.try_get_untracked()) else { return };
    if !silencioso {
        ctx.cargando.set(true);
    }
    let r = armar(ctx.p, anio, mes).await;
    if ctx.generacion.try_get_value() != Some(gen) {
        return; // se cambió de hoja mientras cargaba
    }
    match r {
        Ok((d, celdas)) => {
            let n = d.filas.len();
            ctx.celdas.try_set(celdas);
            ctx.datos.try_set(Some(d));
            ctx.error.try_set(None);
            ctx.sel.try_update(|s| {
                s.0 = s.0.min(n.saturating_sub(1));
                s.1 = s.1.min(ctx.p.columnas.len() - 1);
            });
            ctx.cargando.try_set(false);
            actualizar_actuales_bu(ctx);
        }
        Err(e) => {
            fallo(&e);
            ctx.error.try_set(Some(format!("No se pudo cargar: {}", e.mensaje)));
            ctx.cargando.try_set(false);
        }
    }
}

/// Recarga agrupada (400 ms) y nunca mientras se edita una celda.
fn programar_recarga(ctx: Ctx) {
    let Some(t) = ctx.recarga.try_get_value().map(|t| t + 1) else { return };
    ctx.recarga.set_value(t);
    spawn_local(async move {
        gloo_timers::future::TimeoutFuture::new(400).await;
        if ctx.recarga.try_get_value() != Some(t) {
            return;
        }
        if ctx.editando.try_get_untracked().flatten().is_some() {
            programar_recarga(ctx);
            return;
        }
        cargar(ctx, true).await;
    });
}

fn actualizar_actuales_bu(ctx: Ctx) {
    if !ctx.es_bu() {
        return;
    }
    let (ha, hm) = hoy_am();
    let Some(d) = ctx.datos.try_get_untracked().flatten() else { return };
    if d.anio == ha && d.mes == hm {
        ctx.actuales_bu.try_set(d.filas.len().to_string());
        return;
    }
    spawn_local(async move {
        let t = match datos::actuales_bu(&d.personas_hoy).await {
            Ok(ids) => ids.len().to_string(),
            Err(_) => "—".into(),
        };
        ctx.actuales_bu.try_set(t);
    });
}

/// Cambio en tiempo real. Las celdas de esta hoja se aplican en el lugar (sin recargar todo).
fn al_cambiar(ctx: Ctx, c: &realtime::Cambio) {
    if c.tabla == "inactividades" {
        programar_recarga(ctx);
        return;
    }
    let fila = if c.nuevo.get("categoria").is_some() { &c.nuevo } else { &c.viejo };
    let cat = fila.get("categoria").and_then(Value::as_str).map(String::from);
    if ctx.es_bu() && cat.as_deref().map(|x| x == "bu").unwrap_or(true) {
        datos::invalidar_actuales_bu();
        actualizar_actuales_bu(ctx);
    }
    let (Some(anio), Some(mes)) = (ctx.anio.try_get_untracked(), ctx.mes.try_get_untracked()) else { return };
    if let Some(cat) = &cat {
        let a = fila.get("anio").and_then(Value::as_i64).unwrap_or(-1);
        let m = fila.get("mes").and_then(Value::as_i64).unwrap_or(-1);
        let per = fila.get("periodo").and_then(Value::as_str).unwrap_or("");
        if cat != ctx.p.id || a != anio as i64 || m != mes as i64 || !per.is_empty() {
            return;
        }
    }
    if c.tipo != "DELETE" {
        if let Ok(r) = serde_json::from_value::<Registro>(c.nuevo.clone()) {
            if r.miembro_id != 0 && r.columna != COL_PLANTEL {
                let en_hoja = ctx.filas().iter().any(|m| m.id == r.miembro_id);
                match ctx.p.columnas.iter().position(|x| x.clave == r.columna) {
                    Some(i) if en_hoja => {
                        ctx.celdas.try_update(|m| {
                            m.insert((r.miembro_id, i), r);
                        });
                        return;
                    }
                    _ if !en_hoja && r.valor.as_deref().map(|v| v.is_empty()).unwrap_or(true) => return,
                    _ => {}
                }
            }
        }
    }
    programar_recarga(ctx);
}

// ------------------------------------------------------------------ guardar celdas

/// Guarda celdas y actualiza la hoja con lo que devolvió el servidor.
pub(crate) async fn guardar(ctx: Ctx, lista: Vec<Value>) -> bool {
    ctx.estado_guardado.try_set("Guardando…".into());
    match datos::guardar_celdas(&lista).await {
        Ok(filas) => {
            ctx.celdas.try_update(|m| {
                for r in filas {
                    if let Some(i) = ctx.p.columnas.iter().position(|c| c.clave == r.columna) {
                        m.insert((r.miembro_id, i), r);
                    }
                }
            });
            ctx.estado_guardado.try_set("Guardado ✓".into());
            true
        }
        Err(e) => {
            ctx.estado_guardado.try_set("Error".into());
            fallo(&e);
            false
        }
    }
}

/// Cambia el valor de una celda al instante y lo guarda en segundo plano; si falla, vuelve atrás.
/// No manda `bloqueado` (el original lo mandaba y podía desbloquear una celda que otro acababa de bloquear).
pub(crate) async fn guardar_valor(ctx: Ctx, f: usize, c: usize, valor: Option<String>) -> bool {
    let Some(m) = ctx.fila(f) else { return false };
    let (anio, mes) = (ctx.anio.get_untracked(), ctx.mes.get_untracked());
    let col = &ctx.p.columnas[c];
    let previo = ctx.reg_untracked(m.id, c);
    let mut nuevo = previo.clone().unwrap_or_else(|| Registro {
        categoria: ctx.p.id.into(),
        anio,
        mes,
        miembro_id: m.id,
        columna: col.clave.into(),
        ..Default::default()
    });
    nuevo.valor = valor.clone();
    ctx.celdas.update(|x| {
        x.insert((m.id, c), nuevo);
    });
    let gen = ctx.generacion.get_value();
    let mut cuerpo = datos::celda(ctx.p.id, anio, mes, m.id, col.clave);
    cuerpo.insert("valor".into(), valor.map(Value::from).unwrap_or(Value::Null));
    let ok = guardar(ctx, vec![Value::Object(cuerpo)]).await;
    if !ok && ctx.generacion.try_get_value() == Some(gen) {
        ctx.celdas.try_update(|x| match previo {
            Some(r) => {
                x.insert((m.id, c), r);
            }
            None => {
                x.remove(&(m.id, c));
            }
        });
    }
    ok
}

/// Bloquea o desbloquea la celda seleccionada.
pub(crate) fn alternar_bloqueo(ctx: Ctx) {
    let (f, c) = ctx.sel.get_untracked();
    if !ctx.editable() || ctx.ver.get_untracked() || ctx.p.columnas[c].tipo == TipoCol::Calculada {
        return;
    }
    let Some(m) = ctx.fila(f) else { return };
    let bloq = ctx.reg_untracked(m.id, c).map(|r| r.bloqueado).unwrap_or(false);
    let mut cuerpo = datos::celda(ctx.p.id, ctx.anio.get_untracked(), ctx.mes.get_untracked(), m.id, ctx.p.columnas[c].clave);
    cuerpo.insert("bloqueado".into(), Value::Bool(!bloq));
    spawn_local(async move {
        guardar(ctx, vec![Value::Object(cuerpo)]).await;
    });
}

/// Bloquear / desbloquear todas las celdas del mes.
pub(crate) fn bloquear_hoja(ctx: Ctx, bloq: bool) {
    if ctx.n_filas() == 0 {
        return;
    }
    spawn_local(async move {
        let hoja = ctx.nombre_hoja();
        let titulo = ctx.p.titulo;
        let (anio, mes) = (ctx.anio.get_untracked(), ctx.mes.get_untracked());
        let mut msg = if bloq {
            format!("Se van a bloquear todas las celdas de {hoja} en {titulo}. Nadie podrá modificarlas hasta desbloquearlas.")
        } else {
            format!("Se van a desbloquear todas las celdas de {hoja} en {titulo}.")
        };
        // Mejora (§11.4.4): avisar que bloquear el mes en curso frena también las sumas automáticas.
        if bloq && (anio, mes) == hoy_am() {
            msg.push_str(" Mientras siga bloqueado, registrar actividades que sumen en esta planilla va a dar error.");
        }
        let ok = confirmar(if bloq { "Bloquear mes" } else { "Desbloquear mes" }, &msg, if bloq { "Bloquear" } else { "Desbloquear" }).await;
        // La vista pudo cerrarse mientras se confirmaba.
        if !ok || ctx.datos.try_get_untracked().flatten().is_none() {
            return;
        }
        let filas = ctx.filas();
        let ids: Vec<i64> = filas.iter().map(|m| m.id).collect();
        let editables: Vec<(usize, &'static str)> =
            ctx.p.columnas.iter().enumerate().filter(|(_, c)| c.tipo != TipoCol::Calculada).map(|(i, c)| (i, c.clave)).collect();
        let claves: Vec<&str> = editables.iter().map(|x| x.1).collect();
        ctx.estado_guardado.try_set("Guardando…".into());
        let mut res = datos::bloquear_existentes(ctx.p.id, anio, mes, &claves, &ids, bloq).await;
        if bloq {
            if let Ok(hechas) = &mut res {
                // Las celdas vacías que todavía no existen se crean bloqueadas.
                let ya: HashSet<(i64, String)> = ctx
                    .celdas
                    .try_with_untracked(|m| m.values().map(|r| (r.miembro_id, r.columna.clone())).collect::<HashSet<_>>())
                    .unwrap_or_default()
                    .into_iter()
                    .chain(hechas.iter().map(|r| (r.miembro_id, r.columna.clone())))
                    .collect();
                let faltan: Vec<Value> = ids
                    .iter()
                    .flat_map(|id| editables.iter().map(move |(_, k)| (*id, *k)))
                    .filter(|(id, k)| !ya.contains(&(*id, k.to_string())))
                    .map(|(id, k)| {
                        let mut c = datos::celda(ctx.p.id, anio, mes, id, k);
                        c.insert("bloqueado".into(), Value::Bool(true));
                        Value::Object(c)
                    })
                    .collect();
                match datos::guardar_celdas(&faltan).await {
                    Ok(v) => hechas.extend(v),
                    Err(e) => res = Err(e),
                }
            }
        }
        match res {
            Ok(filas) => {
                ctx.celdas.try_update(|m| {
                    for r in filas {
                        if let Some(i) = ctx.p.columnas.iter().position(|c| c.clave == r.columna) {
                            m.insert((r.miembro_id, i), r);
                        }
                    }
                });
                ctx.estado_guardado.try_set("Guardado ✓".into());
                aviso(if bloq { "Bloqueado." } else { "Desbloqueado." });
            }
            Err(e) => {
                ctx.estado_guardado.try_set("Error".into());
                fallo(&e);
                cargar(ctx, true).await;
            }
        }
    });
}

/// Exportar CSV: `Miembro;Rango;{fijas};{columnas}` con BOM, `;` y CRLF.
fn exportar_csv(ctx: Ctx) {
    let p = ctx.p;
    let mut filas: Vec<Vec<String>> = vec![];
    let mut cab = vec!["Miembro".to_string(), "Rango".to_string()];
    if p.fija_fecha_ingreso {
        cab.push("Fecha ingreso".into());
    }
    cab.extend(p.columnas.iter().map(|c| c.nombre.to_string()));
    filas.push(cab);
    ctx.celdas.with_untracked(|cs| {
        for m in ctx.filas().iter() {
            let calc = calcular_fila(p, m, cs);
            let mut f = vec![m.nombre.clone(), m.grado().to_string()];
            if p.fija_fecha_ingreso {
                f.push(valor_fijo(m));
            }
            for (i, c) in p.columnas.iter().enumerate() {
                f.push(if c.tipo == TipoCol::Calculada {
                    texto_calc(&calc[i])
                } else {
                    cs.get(&(m.id, i)).and_then(|r| r.valor.clone()).unwrap_or_default()
                });
            }
            filas.push(f);
        }
    });
    let (anio, mes) = (ctx.anio.get_untracked(), ctx.mes.get_untracked());
    let texto = filas.iter().map(|f| f.iter().map(|v| util::celda_csv(v, false)).collect::<Vec<_>>().join(";")).collect::<Vec<_>>().join("\r\n");
    util::descargar(&format!("{}_{anio}_{mes:02}_{}.csv", p.id, nombre_mes(mes)), &texto, "text/csv;charset=utf-8");
}

// ------------------------------------------------------------------ período (por planilla, en la sesión)

thread_local! {
    static PERIODOS: RefCell<HashMap<&'static str, (i32, u32)>> = RefCell::new(HashMap::new());
}

fn periodo_inicial(id: &'static str, ruta: &Ruta) -> (i32, u32) {
    let de_url = ruta.param("anio").and_then(|a| a.parse::<i32>().ok()).zip(ruta.param("mes").and_then(|m| m.parse::<u32>().ok()));
    if let Some((a, m)) = de_url.filter(|(a, m)| (2000..=2100).contains(a) && (1..=12).contains(m)) {
        return (a, m);
    }
    PERIODOS.with(|p| p.borrow().get(id).copied()).unwrap_or_else(hoy_am)
}

fn cambiar_periodo(ctx: Ctx, anio: i32, mes: u32) {
    ctx.anio.set(anio);
    ctx.mes.set(mes);
    PERIODOS.with(|p| p.borrow_mut().insert(ctx.p.id, (anio, mes)));
    reemplazar_url(&format!("#/{}?anio={anio}&mes={mes}", ctx.p.id));
    ctx.menu.set(None);
    spawn_local(cargar(ctx, false));
}

// ------------------------------------------------------------------ componente

#[component]
pub fn Planilla(id: &'static str, ruta: Ruta) -> impl IntoView {
    if id == "bu" && ruta.param("ver").as_deref() == Some("info") {
        return view! { <info::InfoBU/> }.into_any();
    }
    let Some(p) = config::planilla(id) else {
        return view! { <div class="vacio">"Sección desconocida."</div> }.into_any();
    };
    let a = app();
    let (anio0, mes0) = periodo_inicial(id, &ruta);
    let clave_modo = format!("bd21_modo_{id}");
    let editable0 = a.puede_editar_seccion(id);
    let ctx = Ctx {
        p,
        anio: RwSignal::new(anio0),
        mes: RwSignal::new(mes0),
        datos: RwSignal::new(None),
        celdas: RwSignal::new(HashMap::new()),
        cargando: RwSignal::new(true),
        error: RwSignal::new(None),
        ver: RwSignal::new(!(editable0 && util::storage_get(&clave_modo).as_deref() == Some("planilla"))),
        sel: RwSignal::new((0, 0)),
        editando: RwSignal::new(None),
        texto_ed: RwSignal::new(String::new()),
        estado_guardado: RwSignal::new(String::new()),
        busqueda: RwSignal::new(String::new()),
        orden: RwSignal::new(None),
        menu: RwSignal::new(None),
        actuales_bu: RwSignal::new("…".into()),
        generacion: StoredValue::new(0),
        recarga: StoredValue::new(0),
    };
    spawn_local(cargar(ctx, false));

    // Tiempo real: cambios de celdas (deltas) y de avisos de inactividad.
    let id_rt = realtime::suscribir(&["registros", "inactividades"], move |c| al_cambiar(ctx, c));
    on_cleanup(move || realtime::cancelar(id_rt));

    // Ancho de columnas: se recalcula cuando se vuelve a dibujar la hoja (cambio de mes, datos nuevos, modo, búsqueda…).
    let cont = NodeRef::<leptos::html::Div>::new();
    Effect::new(move |_| {
        ctx.datos.track();
        ctx.ver.track();
        ctx.cargando.track();
        if ctx.ver.get() {
            ctx.busqueda.track();
            ctx.orden.track();
            ctx.celdas.track();
            a.ordenando.track();
        }
        spawn_local(async move {
            tras_dibujar().await;
            if let Some(el) = cont.get_untracked() {
                anchos::ajustar(&el);
            }
        });
    });

    let es_bu = ctx.es_bu();
    let editable = move || ctx.editable();
    let cambiar_modo = move |ver: bool| {
        if ctx.ver.get_untracked() == ver || ctx.editando.get_untracked().is_some() {
            return;
        }
        ctx.ver.set(ver);
        util::storage_set(&format!("bd21_modo_{}", ctx.p.id), if ver { "ver" } else { "planilla" });
        if !ver {
            spawn_local(async move {
                tras_dibujar().await;
                enfocar_hoja();
            });
        }
    };
    let selector_modo = move || {
        view! {
            <div class="selector-modo" role="tablist" aria-label="Modo">
                <button data-modo="ver" role="tab" class={move || if ctx.ver.get() { "activo" } else { "" }}
                    aria-selected=move || ctx.ver.get().to_string() on:click=move |_| cambiar_modo(true)>"👁 Vista"</button>
                <button data-modo="planilla" role="tab" class={move || if ctx.ver.get() { "" } else { "activo" }}
                    aria-selected=move || (!ctx.ver.get()).to_string() on:click=move |_| cambiar_modo(false)>"✎ Editar planilla"</button>
            </div>
        }
    };
    let selector_anio = move || {
        view! {
            <div class="selector-anio">
                <button aria-label="Año anterior" on:click=move |_| cambiar_periodo(ctx, ctx.anio.get_untracked() - 1, ctx.mes.get_untracked())>"‹"</button>
                <span id="txt-anio">{move || ctx.anio.get()}</span>
                <button aria-label="Año siguiente" on:click=move |_| cambiar_periodo(ctx, ctx.anio.get_untracked() + 1, ctx.mes.get_untracked())>"›"</button>
            </div>
        }
    };
    let meses = move || {
        view! {
            <div class="meses" id="meses">
                {MESES.iter().enumerate().map(|(i, m)| {
                    let n = i as u32 + 1;
                    view! {
                        <button class={move || if ctx.mes.get() == n { "mes activo" } else { "mes" }} data-mes=n
                            on:click=move |_| cambiar_periodo(ctx, ctx.anio.get_untracked(), n)>{*m}</button>
                    }
                }).collect_view()}
            </div>
        }
    };
    let oculto_edicion = move || !editable() || ctx.ver.get();
    let btn_bloq_celda = move || {
        view! {
            <button class="btn chico" id="btn-bloq-celda" title="Bloquear o desbloquear la celda seleccionada (Ctrl+B)"
                hidden=oculto_edicion
                disabled=move || {
                    let (_, c) = ctx.sel.get();
                    ctx.datos.with(|d| d.as_ref().map(|d| d.filas.is_empty()).unwrap_or(true)) || ctx.p.columnas[c].tipo == TipoCol::Calculada
                }
                on:click=move |_| alternar_bloqueo(ctx)>
                {move || {
                    let (f, c) = ctx.sel.get();
                    let mid = ctx.datos.with(|d| d.as_ref().and_then(|d| d.filas.get(f).map(|m| m.id)));
                    let bloq = mid.map(|id| ctx.celdas.with(|m| m.get(&(id, c)).map(|r| r.bloqueado).unwrap_or(false))).unwrap_or(false);
                    if bloq { "🔓 Desbloquear celda" } else { "🔒 Bloquear celda" }
                }}
            </button>
            <button class="btn chico" id="btn-bloq-mes" hidden=oculto_edicion on:click=move |_| bloquear_hoja(ctx, true)>"Bloquear mes"</button>
            <button class="btn chico" id="btn-desbloq-mes" hidden=oculto_edicion on:click=move |_| bloquear_hoja(ctx, false)>"Desbloquear mes"</button>
        }
    };
    let datalists = p
        .columnas
        .iter()
        .filter(|c| !c.opciones.is_empty())
        .map(|c| {
            view! {
                <datalist id=format!("op-{}", c.clave)>
                    {c.opciones.iter().map(|o| view! { <option value=*o></option> }).collect_view()}
                </datalist>
            }
        })
        .collect_view();
    let ayuda = move || {
        view! {
            <p class="ayuda" id="ayuda-planilla" hidden=move || ctx.ver.get()>
                "Clic para seleccionar · "<kbd>"Doble clic"</kbd>" o empezá a escribir para editar · "<kbd>"Enter"</kbd>" guarda y baja · "
                <kbd>"Tab"</kbd>" guarda y avanza · "<kbd>"Supr"</kbd>" borra · "<kbd>"Esc"</kbd>" cancela · "<kbd>"Ctrl"</kbd>"+"<kbd>"B"</kbd>
                " bloquea/desbloquea. Las columnas en "<span class="muestra-calc">"gris"</span>" se calculan solas."
                {(!es_bu).then(|| view! {
                    " Los miembros salen de "<a href="#/miembros">"Miembros de la legión"</a>", ordenados por rango."
                })}
            </p>
        }
    };

    let (ha, hm) = hoy_am();
    let cabecera = if es_bu {
        let ve_peticiones = a.mi_rango() >= 6 || a.es_admin();
        view! {
            {info::pestanas("planilla")}
            <div class="bu-cabecera">
                <label class="bu-buscar" hidden=move || !ctx.ver.get()>
                    <span aria-hidden="true">"⌕"</span>
                    <input class="entrada" id="vista-buscar" type="search" placeholder="Buscar por nombre…" autocomplete="off"
                        prop:value=move || ctx.busqueda.get() on:input=move |e| ctx.busqueda.set(valor(&e))/>
                </label>
                <span class="bu-actuales" id="bu-actuales" title=format!("Miembros en la planilla de {} {ha}", nombre_mes(hm))>
                    "👥 "<b>{move || ctx.actuales_bu.get()}</b>" miembros actuales"
                </span>
                <span class="espacio"></span>
                {move || editable().then(selector_modo)}
                {ve_peticiones.then(|| view! { <peticiones::BotonPeticiones ctx=ctx/> })}
                <button class="btn chico" id="btn-csv" title="Descargar la planilla del mes en CSV" on:click=move |_| exportar_csv(ctx)>"⬇ Exportar"</button>
            </div>
            <div class="bu-meses">{selector_anio()}{meses()}</div>
            <div class="bu-herr-edicion" id="bu-herr-edicion" hidden=oculto_edicion>
                <button class="btn chico" id="btn-nombres" title="Agregar, editar o quitar nombres de la planilla de este mes"
                    hidden=oculto_edicion on:click=move |_| nombres::abrir(ctx)>"👥 Nombres del mes"</button>
                {btn_bloq_celda()}
            </div>
        }
        .into_any()
    } else {
        view! {
            <div class="herramientas">
                {selector_anio()}
                <span class="bu-actuales cat-actuales" id="cat-actuales" title="Miembros actuales de la legión en esta planilla">
                    {move || actuales_categoria(ctx)}
                </span>
                <span class="espacio"></span>
                {move || if editable() { selector_modo().into_any() } else { view! { <span class="chip">"👁 Solo lectura"</span> }.into_any() }}
                {btn_bloq_celda()}
                <button class="btn chico" id="btn-csv" on:click=move |_| exportar_csv(ctx)>"Exportar CSV"</button>
            </div>
            {meses()}
        }
        .into_any()
    };

    view! {
        {cabecera}
        <div class="barra-formula" id="barra-formula" hidden=move || ctx.ver.get()>
            {hoja::barra_formula(ctx)}
        </div>
        <div node_ref=cont id="hoja-cont" tabindex="0"
            class=move || {
                let ver = ctx.ver.get();
                let sec = !ver && !ctx.p.secciones.is_empty();
                format!("hoja-contenedor{}{}", if ver { " modo-ver" } else { "" }, if sec { " con-secciones" } else { "" })
            }
            on:keydown=move |e| hoja::tecla(ctx, e)
            on:mouseover=anchos::titulo_cortado
            on:dragstart=orden::al_arrastrar
            on:dragover=orden::al_pasar
            on:drop=orden::al_soltar
            on:dragend=orden::al_terminar>
            {move || contenido(ctx)}
        </div>
        {datalists}
        {ayuda()}
        {move || ctx.menu.get().map(|m| view! { <insignia::MenuFlotante ctx=ctx menu=m/> })}
    }
    .into_any()
}

pub(crate) fn enfocar_hoja() {
    use wasm_bindgen::JsCast;
    if let Some(el) = util::window()
        .document()
        .and_then(|d| d.get_element_by_id("hoja-cont"))
        .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let o = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&o, &"preventScroll".into(), &true.into());
        if let Ok(f) = js_sys::Reflect::get(&el, &"focus".into()).and_then(|f| f.dyn_into::<js_sys::Function>()) {
            let _ = f.call1(&el, &o);
        }
    }
}

/// Lo que va dentro de `#hoja-cont`: cargando, error, vacío, Vista o Planilla.
fn contenido(ctx: Ctx) -> AnyView {
    if ctx.cargando.get() {
        return view! { <div class="vacio">"Cargando…"</div> }.into_any();
    }
    if let Some(e) = ctx.error.get() {
        return view! { <div class="vacio">{e}</div> }.into_any();
    }
    let vacia = ctx.datos.with(|d| d.as_ref().map(|d| d.filas.is_empty()).unwrap_or(true));
    let ver = ctx.ver.get();
    if vacia {
        let hoja = ctx.nombre_hoja();
        let titulo = ctx.p.titulo;
        return if ctx.p.plantel {
            let editable = ctx.editable();
            view! {
                <div class="vacio">"No hay datos de "<strong>{titulo}</strong>{format!(" para {hoja}.")}
                    {editable.then(|| view! {
                        <br/><br/><button class="btn" data-abrir-nombres on:click=move |_| nombres::abrir(ctx)>"👥 Agregar nombres"</button>
                    })}
                </div>
            }
            .into_any()
        } else {
            view! {
                <div class="vacio">"No hay miembros para "<strong>{titulo}</strong>{format!(" en {hoja}.")}<br/><br/>
                    <a class="btn" href="#/miembros">"Ir a Miembros"</a>
                </div>
            }
            .into_any()
        };
    }
    if ver {
        vista::vista(ctx)
    } else {
        hoja::hoja(ctx)
    }
}

/// "👥 3 Comandantes · 5 Oficiales" (miembros de HOY que entran en la planilla).
fn actuales_categoria(ctx: Ctx) -> AnyView {
    let p = ctx.p;
    let Some(personas) = ctx.datos.with(|d| d.as_ref().map(|d| d.personas_hoy.clone())) else {
        return view! { "👥 …" }.into_any();
    };
    let actuales: Vec<&Miembro> =
        personas.iter().filter(|m| m.activo && p.incluye.contains(&m.categoria.as_str()) && (!p.solo_elites || m.es_elite())).collect();
    let partes: Vec<(usize, String)> = if !p.secciones.is_empty() {
        p.secciones
            .iter()
            .map(|s| (actuales.iter().filter(|m| s.valores.contains(&m.elite())).count(), s.titulo.trim_end_matches(" Élites").to_string()))
            .collect()
    } else {
        p.incluye
            .iter()
            .map(|k| {
                let t = config::titulo_categoria(k);
                (actuales.iter().filter(|m| m.categoria == *k).count(), if t.is_empty() { k.to_string() } else { t.to_string() })
            })
            .collect()
    };
    let singular = |t: &str| -> String {
        if t == "Comandantes" {
            "Comandante".into()
        } else if let Some(x) = t.strip_suffix("es") {
            x.into()
        } else {
            t.strip_suffix('s').unwrap_or(t).into()
        }
    };
    let n = partes.len();
    view! {
        "👥 "
        {partes.into_iter().enumerate().map(|(i, (k, t))| {
            let t = if k == 1 { singular(&t) } else { t };
            view! { <b>{k}</b>{format!(" {t}")}{(i + 1 < n).then(|| view! { <i>"·"</i> })} }
        }).collect_view()}
    }
    .into_any()
}

/// Aviso de error de validación compartido por la edición y la carga rápida.
pub(crate) fn error_numero(col: &Columna) {
    aviso_error(format!("\"{}\" solo acepta números.", col.nombre));
}

/// ¿Texto que `Number()` acepta como número?
pub(crate) fn parece_numero(v: &str) -> bool {
    let t = v.trim();
    t.is_empty() || t.parse::<f64>().map(|x| x.is_finite()).unwrap_or(false)
}
