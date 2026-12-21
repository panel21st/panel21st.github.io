//! Acceso a datos propio de las planillas (registros, plantel de la BU, peticiones, tropas).
//!
//! Mejora: todas las lecturas paginan (`todos()`); el original perdía celdas pasadas las 1000 filas.

use std::cell::RefCell;
use std::collections::HashSet;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::R;
use crate::modelos::{Actividad, Inactividad, Miembro, Registro};
use crate::sb::rest::{de, rpc};

pub const COL_PLANTEL: &str = "_plantel";
const CONFLICTO_CELDA: &str = "categoria,anio,mes,periodo,miembro_id,columna";

/// Todas las celdas de una hoja mensual.
pub async fn listar_registros(cat: &str, anio: i32, mes: u32) -> R<Vec<Registro>> {
    de("registros")
        .select("*")
        .eq("categoria", cat)
        .eq("anio", anio)
        .eq("mes", mes)
        .eq("periodo", "")
        .order("id", true)
        .todos()
        .await
}

/// Celdas de una planilla en todo un año (sin `_plantel`), para los tops de la BU.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct CeldaAnio {
    pub miembro_id: i64,
    pub mes: u32,
    pub columna: String,
    pub valor: Option<String>,
}

pub async fn listar_registros_anio(cat: &str, anio: i32) -> R<Vec<CeldaAnio>> {
    de("registros")
        .select("id,miembro_id,mes,columna,valor")
        .eq("categoria", cat)
        .eq("anio", anio)
        .neq("columna", COL_PLANTEL)
        .order("id", true)
        .todos()
        .await
}

/// UPSERT de celdas (todas con las mismas claves). Devuelve las filas guardadas.
pub async fn guardar_celdas(celdas: &[Value]) -> R<Vec<Registro>> {
    if celdas.is_empty() {
        return Ok(vec![]);
    }
    let mut out = Vec::with_capacity(celdas.len());
    // De a 500 para no armar pedidos enormes.
    for lote in celdas.chunks(500) {
        let r: Vec<Registro> = de("registros").upsert(&lote, CONFLICTO_CELDA).await?;
        out.extend(r);
    }
    Ok(out)
}

/// Celda base para guardar: `{categoria, anio, mes, periodo, miembro_id, columna}` + lo que se agregue.
pub fn celda(cat: &str, anio: i32, mes: u32, miembro_id: i64, columna: &str) -> serde_json::Map<String, Value> {
    let mut m = serde_json::Map::new();
    m.insert("categoria".into(), json!(cat));
    m.insert("anio".into(), json!(anio));
    m.insert("mes".into(), json!(mes));
    m.insert("periodo".into(), json!(""));
    m.insert("miembro_id".into(), json!(miembro_id));
    m.insert("columna".into(), json!(columna));
    m
}

/// Bloquea o desbloquea de una vez las celdas existentes de una hoja (un solo UPDATE, en vez de un upsert por celda).
pub async fn bloquear_existentes(cat: &str, anio: i32, mes: u32, columnas: &[&str], ids: &[i64], bloquear: bool) -> R<Vec<Registro>> {
    let mut out = vec![];
    for lote in ids.chunks(150) {
        let mut q = de("registros")
            .eq("categoria", cat)
            .eq("anio", anio)
            .eq("mes", mes)
            .eq("periodo", "")
            .en("columna", columnas)
            .en("miembro_id", lote);
        if !bloquear {
            q = q.eq("bloqueado", true);
        }
        let r: Vec<Registro> = q.update(&json!({ "bloqueado": bloquear })).await?;
        out.extend(r);
    }
    Ok(out)
}

/// Mes (año, mes) más reciente que cumple el filtro y tiene plantel, con sus ids.
async fn plantel_hasta(cat: &str, anio: i32, mes: u32, incluir_mes: bool) -> R<Option<(i32, u32, Vec<i64>)>> {
    let op = if incluir_mes { "lte" } else { "lt" };
    let ult: Option<Value> = de("registros")
        .select("anio,mes")
        .eq("categoria", cat)
        .eq("columna", COL_PLANTEL)
        .no_null("valor")
        .or(&format!("anio.lt.{anio},and(anio.eq.{anio},mes.{op}.{mes})"))
        .order("anio", false)
        .order("mes", false)
        .uno()
        .await?;
    let Some(u) = ult else { return Ok(None) };
    let (a, m) = (u["anio"].as_i64().unwrap_or(0) as i32, u["mes"].as_i64().unwrap_or(0) as u32);
    let filas: Vec<Value> = de("registros")
        .select("id,miembro_id")
        .eq("categoria", cat)
        .eq("columna", COL_PLANTEL)
        .no_null("valor")
        .eq("anio", a)
        .eq("mes", m)
        .eq("periodo", "")
        .order("id", true)
        .todos()
        .await?;
    Ok(Some((a, m, filas.into_iter().filter_map(|f| f["miembro_id"].as_i64()).collect())))
}

/// La última planilla con nombres ANTERIOR a ese mes.
pub async fn plantel_anterior(cat: &str, anio: i32, mes: u32) -> R<Option<(i32, u32, Vec<i64>)>> {
    plantel_hasta(cat, anio, mes, false).await
}

/// Quién figura en la BU en un mes: su planilla o, si no tiene, la última anterior (`idsBUDelMes`).
pub async fn ids_bu_del_mes(anio: i32, mes: u32) -> R<HashSet<i64>> {
    Ok(plantel_hasta("bu", anio, mes, true).await?.map(|(_, _, ids)| ids.into_iter().collect()).unwrap_or_default())
}

// ------------------------------------------------------------------ miembros actuales de la BU (con cache)

thread_local! {
    static ACTUALES_BU: RefCell<Option<Vec<i64>>> = const { RefCell::new(None) };
}

pub fn invalidar_actuales_bu() {
    ACTUALES_BU.with(|c| *c.borrow_mut() = None);
}

/// Miembros actuales de la BU: los de la planilla del mes en curso (si todavía no tiene nombres propios, los de la última,
/// activos) más los que tienen datos en el mes. `personas` = legión + tropas de hoy.
pub async fn actuales_bu(personas: &[Miembro]) -> R<Vec<i64>> {
    if let Some(v) = ACTUALES_BU.with(|c| c.borrow().clone()) {
        return Ok(v);
    }
    let h = crate::util::hoy();
    let (anio, mes) = (chrono::Datelike::year(&h), chrono::Datelike::month(&h));
    let (regs, prev) = futures::join!(listar_registros("bu", anio, mes), plantel_anterior("bu", anio, mes));
    let regs = regs?;
    let prev = prev.unwrap_or_default();
    let plantel: Vec<i64> = regs.iter().filter(|r| r.columna == COL_PLANTEL && r.valor.is_some()).map(|r| r.miembro_id).collect();
    let con_datos = regs
        .iter()
        .filter(|r| r.columna != COL_PLANTEL && r.valor.as_deref().map(|v| !v.is_empty()).unwrap_or(false))
        .map(|r| r.miembro_id);
    let mut ids: Vec<i64> = vec![];
    let mut vistos = HashSet::new();
    let base: Vec<i64> = if !plantel.is_empty() {
        plantel
    } else {
        prev.map(|(_, _, ids)| ids)
            .unwrap_or_default()
            .into_iter()
            .filter(|id| personas.iter().any(|p| p.id == *id && p.activo))
            .collect()
    };
    for id in base.into_iter().chain(con_datos) {
        if personas.iter().any(|p| p.id == id) && vistos.insert(id) {
            ids.push(id);
        }
    }
    ACTUALES_BU.with(|c| *c.borrow_mut() = Some(ids.clone()));
    Ok(ids)
}

// ------------------------------------------------------------------ inactividades y actividades

/// Avisos que se superponen con el rango de fechas.
pub async fn inactividades_entre(desde: &str, hasta: &str) -> R<Vec<Inactividad>> {
    de("inactividades").select("*").lte("desde", hasta).gte("hasta", desde).order("desde", true).order("id", true).todos().await
}

/// Actividades vigentes de un tipo (p. ej. el historial de Try BU).
pub async fn actividades_tipo(tipo: &str) -> R<Vec<Actividad>> {
    de("actividades").select("*").eq("tipo", tipo).eq("anulada", false).order("fecha", false).order("id", false).todos().await
}

// ------------------------------------------------------------------ tropas

pub async fn crear_tropa(nombre: &str, grado: &str) -> R<Miembro> {
    let cat = crate::util::categoria_de_rango(grado).unwrap_or("soldados");
    let mut v: Vec<Miembro> = de("tropas").insert(&json!({ "nombre": nombre, "grado": grado, "categoria": cat, "activo": true })).await?;
    let mut t = v.pop().ok_or_else(|| crate::sb::Error::nuevo("No se pudo crear la tropa."))?;
    t.tropa = true;
    Ok(t)
}

pub async fn editar_tropa(id: i64, nombre: &str, grado: &str) -> R<()> {
    let cat = crate::util::categoria_de_rango(grado).unwrap_or("soldados");
    de("tropas").eq("id", id).update_sin(&json!({ "nombre": nombre, "grado": grado, "categoria": cat })).await
}

// ------------------------------------------------------------------ peticiones de la BU

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Pendiente {
    pub id: i64,
    pub informe: String,
    pub link: String,
    pub columna: String,
    pub anio: i32,
    pub mes: u32,
    pub nombre: String,
    pub grado: String,
    pub alias: String,
    pub candidatos: Vec<i64>,
}

pub async fn pendientes_bu() -> R<Vec<Pendiente>> {
    de("bu_pendientes").select("*").eq("estado", "pendiente").order("creado_en", true).order("id", true).todos().await
}

/// accion: asignar | agregar (miembro) · crear (nombre, grado) · rechazar. Devuelve el id de la persona.
pub async fn resolver_peticion(ids: &[i64], accion: &str, miembro: Option<i64>, nombre: &str, grado: &str) -> R<Option<i64>> {
    let v: Value = rpc(
        "resolver_peticion_bu",
        json!({ "p_ids": ids, "p_accion": accion, "p_miembro": miembro, "p_nombre": nombre, "p_grado": grado }),
    )
    .await?;
    Ok(v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
}

// ------------------------------------------------------------------ modo orden

/// Reparte los lugares que ya ocupan esos miembros (dentro de su rango) en el nuevo orden.
pub async fn guardar_orden(ids: &[i64]) -> R<()> {
    use crate::util::norm_rango;
    let todos = crate::api::listar_miembros().await?;
    let elegidos: Vec<&Miembro> = ids.iter().filter_map(|id| todos.iter().find(|m| m.id == *id)).collect();
    let mut rangos: Vec<String> = vec![];
    for m in &elegidos {
        let r = norm_rango(m.grado());
        if !rangos.contains(&r) {
            rangos.push(r);
        }
    }
    let mut cambios = vec![];
    for rg in rangos {
        let mut lista: Vec<&Miembro> = todos.iter().filter(|m| norm_rango(m.grado()) == rg).collect();
        lista.sort_by(|a, b| crate::modelos::comparar_rango(a, b));
        let nuevos: Vec<&&Miembro> = elegidos.iter().filter(|m| norm_rango(m.grado()) == rg).collect();
        let set: HashSet<i64> = nuevos.iter().map(|m| m.id).collect();
        let mut k = 0;
        for (i, m) in lista.iter().enumerate() {
            let m = if set.contains(&m.id) {
                let x = nuevos[k];
                k += 1;
                *x
            } else {
                *m
            };
            let o = ((i + 1) * 10) as i64;
            if m.orden != Some(o) {
                cambios.push(json!({ "id": m.id, "orden": o }));
            }
        }
    }
    if cambios.is_empty() {
        return Ok(());
    }
    crate::sb::rest::rpc_sin("ordenar_miembros", json!({ "p_orden": cambios })).await
}
