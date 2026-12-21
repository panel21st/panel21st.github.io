//! Funciones de datos compartidas (equivalentes a `js/api.js`). Los módulos usan `sb::rest` directamente para lo propio.

use serde_json::json;

use crate::modelos::*;
use crate::sb::rest::{de, rpc, rpc_sin};
use crate::sb::{auth, Error};

pub type R<T> = Result<T, Error>;

// ------------------------------------------------------------------ cuenta

/// Perfil de la sesión actual (`perfilDe` del original). None = sin sesión.
pub async fn sesion_actual() -> R<Option<Perfil>> {
    let Some(s) = auth::sesion() else { return Ok(None) };
    let id = s.usuario_id();
    let p: Option<Perfil> = de("perfiles").select("*").eq("id", &id).uno().await?;
    let Some(p) = p else {
        return Ok(Some(Perfil { id, nombre: "Cuenta nueva".into(), rango: 1, estado: "pendiente".into(), ..Default::default() }));
    };
    // Si ya autorizó Discord pero el perfil todavía no lo tiene, se guarda.
    if p.sin_discord() {
        let _ = auth::actualizar_usuario().await;
        if auth::sesion().map(|s| s.tiene_discord()).unwrap_or(false) {
            let v: Perfil = rpc("vincular_discord", json!({})).await?;
            return Ok(Some(v));
        }
    }
    Ok(Some(p))
}

pub async fn completar_datos_cuenta(grado: &str, clon: &str, jedi: &str, steam: &str) -> R<()> {
    rpc_sin("completar_datos_cuenta", json!({ "p_grado": grado, "p_clon": clon, "p_jedi": jedi, "p_steam": steam })).await
}

pub async fn listar_perfiles() -> R<Vec<Perfil>> {
    de("perfiles").select("*").order("creado_en", true).todos().await
}

pub async fn contar_pendientes() -> R<usize> {
    de("perfiles").select("id").eq("estado", "pendiente").contar().await
}

pub async fn marcar_notificaciones_vistas() -> R<()> {
    rpc_sin("marcar_notificaciones_vistas", json!({})).await
}

pub async fn elegir_modelo(clave: Option<&str>) -> R<()> {
    rpc_sin("elegir_modelo", json!({ "p_modelo": clave })).await
}

// ------------------------------------------------------------------ ajustes y herramientas

pub async fn obtener_ajustes() -> R<serde_json::Map<String, serde_json::Value>> {
    let filas: Vec<serde_json::Value> = de("ajustes").select("*").get().await?;
    Ok(filas
        .into_iter()
        .filter_map(|f| Some((f.get("clave")?.as_str()?.to_string(), f.get("valor").cloned().unwrap_or_default())))
        .collect())
}

pub async fn listar_bloqueadas() -> R<Vec<String>> {
    let filas: Vec<serde_json::Value> = de("herramientas_bloqueadas").select("id").get().await?;
    Ok(filas.into_iter().filter_map(|f| f.get("id").and_then(|x| x.as_str()).map(String::from)).collect())
}

pub async fn bloquear_herramienta(id: &str, bloquear: bool) -> R<()> {
    if bloquear {
        de("herramientas_bloqueadas").insert_sin(&json!({ "id": id })).await
    } else {
        de("herramientas_bloqueadas").eq("id", id).delete().await
    }
}

// ------------------------------------------------------------------ miembros

pub async fn listar_miembros() -> R<Vec<Miembro>> {
    de("miembros").select("*").order("nombre", true).order("id", true).todos().await
}

pub async fn obtener_miembro(id: i64) -> R<Option<Miembro>> {
    de("miembros").select("*").eq("id", id).uno().await
}

pub async fn listar_tropas() -> R<Vec<Miembro>> {
    let mut t: Vec<Miembro> = de("tropas").select("*").order("nombre", true).order("id", true).todos().await?;
    for x in &mut t {
        x.tropa = true;
    }
    Ok(t)
}

/// Legión + tropas (comparten numeración de ids).
pub async fn listar_personas() -> R<Vec<Miembro>> {
    let (m, t) = futures::join!(listar_miembros(), listar_tropas());
    let mut m = m?;
    m.extend(t?);
    Ok(m)
}

pub async fn listar_historial_rangos() -> R<Vec<HistorialRango>> {
    de("historial_rangos").select("*").order("desde", true).order("miembro_id", true).todos().await
}

/// Ids que figuran en la planilla de BU más reciente.
pub async fn ids_bu_actual() -> R<Vec<i64>> {
    // Una consulta para saber el último mes con plantel y otra para traer ese mes completo (sin tope de 1000).
    let ult: Option<serde_json::Value> = de("registros")
        .select("anio,mes")
        .eq("categoria", "bu")
        .eq("columna", "_plantel")
        .no_null("valor")
        .order("anio", false)
        .order("mes", false)
        .uno()
        .await?;
    let Some(u) = ult else { return Ok(vec![]) };
    let (a, m) = (u["anio"].as_i64().unwrap_or(0), u["mes"].as_i64().unwrap_or(0));
    let filas: Vec<serde_json::Value> = de("registros")
        .select("miembro_id")
        .eq("categoria", "bu")
        .eq("columna", "_plantel")
        .no_null("valor")
        .eq("anio", a)
        .eq("mes", m)
        .order("miembro_id", true)
        .todos()
        .await?;
    Ok(filas.into_iter().filter_map(|f| f["miembro_id"].as_i64()).collect())
}

// ------------------------------------------------------------------ actividades

pub async fn listar_tipos_actividad() -> R<Vec<TipoActividad>> {
    let (t, e) = futures::join!(
        de("tipos_actividad").select("*").order("orden", true).get::<TipoActividad>(),
        de("tipos_actividad_efectos").select("*").get::<EfectoTipo>()
    );
    let (mut t, e) = (t?, e?);
    for x in &mut t {
        x.efectos = e.iter().filter(|y| y.tipo == x.id).cloned().collect();
    }
    Ok(t)
}

pub async fn anular_actividad(id: i64) -> R<()> {
    rpc_sin("anular_actividad", json!({ "p_id": id })).await
}

// ------------------------------------------------------------------ anuncios y eventos

pub async fn listar_anuncios(limite: usize) -> R<Vec<Anuncio>> {
    de("anuncios").select("*").order("creado_en", false).limit(limite).get().await
}

pub async fn listar_eventos(desde: &str, hasta: &str) -> R<Vec<Evento>> {
    de("eventos").select("*").gte("fecha", desde).lte("fecha", hasta).order("fecha", true).order("hora", true).todos().await
}
