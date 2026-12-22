//! Canales de Discord y emoji que usan los formatos. Los carga el Administrador Web (Panel de administrador → Enlaces de
//! Discord) y quedan en `ajustes`, clave `enlaces`. Lo que no está cargado no se muestra: no hay valores de fábrica.

use leptos::prelude::*;
use serde_json::{json, Map, Value};

use crate::estado::app;
use crate::sb::rest::de;
use crate::sb::Error;

pub const CLAVE: &str = "enlaces";
pub const EMOJI: &str = "emoji";

/// (clave, nombre, dónde se usa)
pub const CANALES: [(&str, &str, &str); 6] = [
    ("trys", "Canal de trys", "Registrar actividad: botón \"Ir al canal de Discord\" de los trys"),
    ("entrenamientos", "Canal de entrenamientos", "Registrar actividad: entrenamientos y capacitaciones"),
    ("rol_pj", "Canal de rol de PJ", "Registrar actividad: roles de PJ"),
    ("debrief", "Canal de felicitaciones", "Herramienta de Debrief: botón \"Ir al canal de felicitaciones\""),
    ("faltantes", "Canal para avisar faltantes", "Dentro del debrief: \"Si falta alguno me taguean en…\""),
    ("inactividad", "Canal de inactividades", "Informar inactividad: se abre al copiar el informe"),
];

fn leer(ajustes: &Map<String, Value>, clave: &str) -> Option<String> {
    let v = ajustes.get(CLAVE)?.get(clave)?.as_str()?.trim();
    (!v.is_empty()).then(|| v.to_string())
}

/// Canal cargado (reactivo). None si falta o no es un canal de Discord.
pub fn canal(clave: &str) -> Option<String> {
    app().ajustes.with(|a| leer(a, clave)).filter(|u| es_canal(u))
}

/// Emoji de los formatos (reactivo).
pub fn emoji() -> Option<String> {
    app().ajustes.with(|a| leer(a, EMOJI))
}

/// Valor guardado tal cual, para el formulario.
pub fn guardado(clave: &str) -> String {
    app().ajustes.with_untracked(|a| leer(a, clave)).unwrap_or_default()
}

/// `https://discord.com/channels/<servidor>/<canal>` (mismo patrón que la base).
pub fn es_canal(u: &str) -> bool {
    let Some(resto) = u.strip_prefix("https://") else { return false };
    let Some((host, ruta)) = resto.split_once("/channels/") else { return false };
    let host = host.strip_prefix("ptb.").or_else(|| host.strip_prefix("canary.")).unwrap_or(host);
    let ids: Vec<&str> = ruta.split('/').collect();
    matches!(host, "discord.com" | "discordapp.com")
        && ids.len() == 2
        && ids.iter().all(|x| (15..=22).contains(&x.len()) && x.bytes().all(|b| b.is_ascii_digit()))
}

/// Guarda todos los enlaces (solo el Administrador Web: lo controla la base).
pub async fn guardar(valores: Map<String, Value>) -> Result<(), Error> {
    let filas: Vec<Value> = de("ajustes").eq("clave", CLAVE).update(&json!({ "valor": valores })).await?;
    let Some(v) = filas.first().and_then(|f| f.get("valor")).cloned() else {
        return Err(Error::nuevo("No se guardó: falta actualizar la base de datos o no tenés permiso.".to_string()));
    };
    app().ajustes.update(|a| {
        a.insert(CLAVE.into(), v);
    });
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn canales_validos() {
        assert!(es_canal("https://discord.com/channels/123456789012345678/123456789012345679"));
        assert!(es_canal("https://ptb.discord.com/channels/123456789012345678/123456789012345679"));
        for malo in [
            "",
            "https://discord.gg/abc",
            "http://discord.com/channels/123456789012345678/123456789012345679",
            "https://discord.com/channels/123456789012345678",
            "https://discord.com/channels/@me/123456789012345678",
            "https://discord.com.malo.es/channels/123456789012345678/123456789012345679",
            "https://discord.com/channels/123456789012345678/123456789012345679/123456789012345670",
        ] {
            assert!(!es_canal(malo), "{malo}");
        }
    }

    #[test]
    fn sin_cargar_es_none() {
        let mut a = Map::new();
        assert_eq!(leer(&a, "trys"), None);
        a.insert(CLAVE.into(), json!({ "trys": " ", "debrief": "x" }));
        assert_eq!(leer(&a, "trys"), None);
        assert_eq!(leer(&a, "debrief").as_deref(), Some("x"));
    }
}
