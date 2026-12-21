//! Supabase Storage: fotos de los anuncios (bucket público `anuncios`).

use super::{headers_supabase, http, url_base, Cuerpo, Error};

/// Sube un archivo y devuelve su URL pública.
pub async fn subir(bucket: &str, ruta: &str, blob: web_sys::Blob) -> Result<String, Error> {
    let mut h = headers_supabase().await;
    h.push(("Content-Type", blob.type_()));
    h.push(("Cache-Control", "max-age=31536000".into()));
    h.push(("x-upsert", "false".into()));
    let url = format!("{}/storage/v1/object/{}/{}", url_base(), bucket, ruta);
    http("POST", &url, &h, Some(Cuerpo::Blob(blob))).await?.ok()?;
    Ok(url_publica(bucket, ruta))
}

pub fn url_publica(bucket: &str, ruta: &str) -> String {
    format!("{}/storage/v1/object/public/{}/{}", url_base(), bucket, ruta)
}

/// Borra un archivo a partir de su URL pública (si es de ese bucket).
pub async fn borrar_por_url(bucket: &str, url: &str) -> Result<(), Error> {
    let marca = format!("/object/public/{bucket}/");
    let Some(ruta) = url.split(&marca).nth(1) else { return Ok(()) };
    let mut h = headers_supabase().await;
    h.push(("Content-Type", "application/json".into()));
    let cuerpo = serde_json::json!({ "prefixes": [ruta] }).to_string();
    let url = format!("{}/storage/v1/object/{}", url_base(), bucket);
    http("DELETE", &url, &h, Some(Cuerpo::Texto(cuerpo))).await?.ok()?;
    Ok(())
}
