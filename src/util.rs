//! Utilidades: fechas en hora de España, formato de números y textos, rangos, Steam y descargas.
//!
//! Mejora: TODAS las fechas ("hoy", "mañana", "terminó") se calculan en hora de España sincronizada con el servidor,
//! no con el reloj del navegador (el original mezclaba ambas).

use std::cell::Cell;

use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc};

use crate::config::{CATEGORIA_POR_RANGO, RANGOS_LEGION};

// ------------------------------------------------------------------ reloj

thread_local! {
    /// Diferencia (ms) entre el reloj del servidor y el del navegador.
    static DESFASE: Cell<f64> = const { Cell::new(0.0) };
}

pub fn fijar_desfase(ms: f64) {
    DESFASE.with(|d| d.set(ms));
}

/// Milisegundos epoch reales (los del servidor).
pub fn ahora_ms() -> f64 {
    js_sys::Date::now() + DESFASE.with(|d| d.get())
}

/// Hora peninsular española (Europe/Madrid): CET (UTC+1) en invierno y CEST (UTC+2) en verano, que va del último
/// domingo de marzo a la 01:00 UTC al último domingo de octubre a la 01:00 UTC (regla de la UE).
pub fn zona_es(t: DateTime<Utc>) -> FixedOffset {
    let ultimo_domingo = |mes: u32| {
        let fin = NaiveDate::from_ymd_opt(t.year(), mes, 31).unwrap();
        fin - Duration::days(fin.weekday().num_days_from_sunday() as i64)
    };
    let inicio = ultimo_domingo(3).and_hms_opt(1, 0, 0).unwrap().and_utc();
    let fin = ultimo_domingo(10).and_hms_opt(1, 0, 0).unwrap().and_utc();
    let horas = if t >= inicio && t < fin { 2 } else { 1 };
    FixedOffset::east_opt(horas * 3600).unwrap()
}

/// Instante → fecha y hora de España.
pub fn a_espana(t: DateTime<Utc>) -> NaiveDateTime {
    t.with_timezone(&zona_es(t)).naive_local()
}

pub fn ahora_utc() -> DateTime<Utc> {
    Utc.timestamp_millis_opt(ahora_ms() as i64).single().unwrap_or_else(Utc::now)
}

/// Fecha y hora actuales en España.
pub fn ahora_es() -> NaiveDateTime {
    a_espana(ahora_utc())
}

pub fn hoy() -> NaiveDate {
    ahora_es().date()
}

/// Sincroniza el reloj con `hora_servidor()`. Descarta la medición si el viaje tardó 5 s o más.
pub async fn sincronizar_reloj() {
    let t0 = js_sys::Date::now();
    if let Ok(v) = crate::sb::rest::rpc::<String>("hora_servidor", serde_json::json!({})).await {
        let t1 = js_sys::Date::now();
        if let Some(srv) = parse_ts(&v) {
            if t1 - t0 < 5000.0 {
                fijar_desfase(srv.timestamp_millis() as f64 - (t0 + t1) / 2.0);
            }
        }
    }
}

// ------------------------------------------------------------------ fechas

pub const MESES: [&str; 12] = [
    "Enero", "Febrero", "Marzo", "Abril", "Mayo", "Junio", "Julio", "Agosto", "Septiembre", "Octubre", "Noviembre", "Diciembre",
];
/// Lunes primero.
pub const DIAS: [&str; 7] = ["Lun", "Mar", "Mié", "Jue", "Vie", "Sáb", "Dom"];
pub const DIAS_LARGOS: [&str; 7] = ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"];

pub fn nombre_mes(m: u32) -> &'static str {
    MESES.get((m.max(1) - 1) as usize).copied().unwrap_or("")
}

pub fn capitalizar(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(p) => p.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// `AAAA-MM-DD` → fecha.
pub fn parse_fecha(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d").ok()
}

pub fn iso(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

/// Timestamp de Postgres (`2026-12-21T14:00:00.123+00:00`) → instante.
pub fn parse_ts(s: &str) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .or_else(|| DateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f%#z").ok())
        .or_else(|| DateTime::parse_from_rfc3339(&format!("{}Z", s.trim_end_matches('Z'))).ok())
}

/// Timestamp → hora local de España.
pub fn ts_es(s: &str) -> Option<NaiveDateTime> {
    parse_ts(s).map(|d| a_espana(d.with_timezone(&Utc)))
}

/// `dd/mm/aaaa`
pub fn fecha_corta(d: NaiveDate) -> String {
    d.format("%d/%m/%Y").to_string()
}
/// `dd/mm/aaaa` de un `AAAA-MM-DD` o timestamp.
pub fn fecha_corta_str(s: &str) -> String {
    if s.len() > 10 {
        ts_es(s).map(|d| fecha_corta(d.date())).unwrap_or_default()
    } else {
        parse_fecha(s).map(fecha_corta).unwrap_or_default()
    }
}
/// `dd/mm/aaaa hh:mm` en hora de España.
pub fn fecha_hora_corta(ts: &str) -> String {
    ts_es(ts).map(|d| d.format("%d/%m/%Y %H:%M").to_string()).unwrap_or_default()
}

pub fn dia_semana(d: NaiveDate) -> usize {
    d.weekday().num_days_from_monday() as usize
}

/// "Lunes, 21 de diciembre de 2026"
pub fn fecha_larga(d: NaiveDate) -> String {
    capitalizar(&format!("{}, {} de {} de {}", DIAS_LARGOS[dia_semana(d)], d.day(), nombre_mes(d.month()).to_lowercase(), d.year()))
}
/// "Lunes, 21 de diciembre"
pub fn fecha_larga_sin_anio(d: NaiveDate) -> String {
    capitalizar(&format!("{}, {} de {}", DIAS_LARGOS[dia_semana(d)], d.day(), nombre_mes(d.month()).to_lowercase()))
}
/// "21 de diciembre de 2026"
pub fn fecha_media(d: NaiveDate) -> String {
    format!("{} de {} de {}", d.day(), nombre_mes(d.month()).to_lowercase(), d.year())
}

/// Primer y último día de un mes.
pub fn limites_mes(anio: i32, mes: u32) -> (NaiveDate, NaiveDate) {
    let ini = NaiveDate::from_ymd_opt(anio, mes, 1).unwrap();
    let sig = if mes == 12 { NaiveDate::from_ymd_opt(anio + 1, 1, 1) } else { NaiveDate::from_ymd_opt(anio, mes + 1, 1) }.unwrap();
    (ini, sig - Duration::days(1))
}

/// Suma meses a (año, mes).
pub fn mover_mes(anio: i32, mes: u32, delta: i32) -> (i32, u32) {
    let t = anio * 12 + mes as i32 - 1 + delta;
    (t.div_euclid(12), (t.rem_euclid(12) + 1) as u32)
}

/// "recién", "hace 5 min", "hace 3 h", "hace 2 días", "el 01/02/2026"
pub fn hace_cuanto(ts: &str) -> String {
    let Some(t) = parse_ts(ts) else { return String::new() };
    let s = ((ahora_ms() - t.timestamp_millis() as f64) / 1000.0).max(0.0) as i64;
    if s < 60 {
        "recién".into()
    } else if s < 3600 {
        format!("hace {} min", s / 60)
    } else if s < 86400 {
        format!("hace {} h", s / 3600)
    } else if s < 30 * 86400 {
        let d = s / 86400;
        format!("hace {d} {}", if d == 1 { "día" } else { "días" })
    } else {
        format!("el {}", fecha_corta_str(ts))
    }
}

/// Antigüedad desde una fecha: "menos de un mes" | "N año(s) y M mes(es)".
pub fn antiguedad(desde: NaiveDate) -> String {
    let h = hoy();
    let mut meses = (h.year() - desde.year()) * 12 + h.month() as i32 - desde.month() as i32;
    if h.day() < desde.day() {
        meses -= 1;
    }
    if meses < 1 {
        return "menos de un mes".into();
    }
    let (a, m) = (meses / 12, meses % 12);
    let pa = |n: i32| format!("{n} {}", if n == 1 { "año" } else { "años" });
    let pm = |n: i32| format!("{n} {}", if n == 1 { "mes" } else { "meses" });
    match (a, m) {
        (0, m) => pm(m),
        (a, 0) => pa(a),
        (a, m) => format!("{} y {}", pa(a), pm(m)),
    }
}

/// Hora `H:MM`/`HH:MM` normalizada a `HH:MM` (o None si no es válida).
pub fn norm_hora(h: &str) -> Option<String> {
    let (a, b) = h.trim().get(..5.min(h.trim().len()))?.split_once(':')?;
    let (hh, mm): (u32, u32) = (a.parse().ok()?, b.get(..2)?.parse().ok()?);
    (hh < 24 && mm < 60).then(|| format!("{hh:02}:{mm:02}"))
}

pub fn fecha_hora(fecha: NaiveDate, hora: &str) -> Option<NaiveDateTime> {
    let h = norm_hora(hora)?;
    let (a, b) = h.split_once(':')?;
    fecha.and_hms_opt(a.parse().ok()?, b.parse().ok()?, 0)
}

/// Minutos transcurridos desde un timestamp.
pub fn minutos_desde(ts: &str) -> f64 {
    parse_ts(ts).map(|t| (ahora_ms() - t.timestamp_millis() as f64) / 60000.0).unwrap_or(f64::MAX)
}

pub fn hora_reloj() -> String {
    let a = ahora_es();
    format!("{:02}:{:02}:{:02}", a.hour(), a.minute(), a.second())
}

// ------------------------------------------------------------------ números y textos

/// `parseFloat` con coma decimal; inválido → 0.
pub fn numero(v: &str) -> f64 {
    let t = v.trim().replace(',', ".");
    let fin = t
        .char_indices()
        .take_while(|(i, c)| c.is_ascii_digit() || *c == '.' || (*i == 0 && (*c == '-' || *c == '+')))
        .map(|(i, c)| i + c.len_utf8())
        .last()
        .unwrap_or(0);
    t[..fin].parse::<f64>().unwrap_or(0.0)
}

/// Entero tal cual; si no, 2 decimales sin ceros finales.
pub fn formato_num(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{}", n as i64)
    } else {
        let s = format!("{n:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

pub fn plural(n: i64, uno: &str, varios: &str) -> String {
    format!("{n} {}", if n == 1 { uno } else { varios })
}

/// Escapa HTML (solo para los pocos lugares donde se arma HTML a mano).
pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// Minúsculas, sin acentos, solo `[a-z0-9]` (`nombre_plano` de la base).
pub fn nombre_plano(s: &str) -> String {
    sin_acentos(&s.to_lowercase()).chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

pub fn sin_acentos(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'Á' | 'À' | 'Ä' | 'Â' => 'A',
            'É' | 'È' | 'Ë' | 'Ê' => 'E',
            'Í' | 'Ì' | 'Ï' | 'Î' => 'I',
            'Ó' | 'Ò' | 'Ö' | 'Ô' => 'O',
            'Ú' | 'Ù' | 'Ü' | 'Û' => 'U',
            'ñ' => 'n',
            'Ñ' => 'N',
            'ç' => 'c',
            x => x,
        })
        .collect()
}

/// Para buscadores: minúsculas y sin acentos.
pub fn para_buscar(s: &str) -> String {
    sin_acentos(&s.to_lowercase())
}

/// ¿URL https segura para un `href`? (defensa en profundidad contra `javascript:`).
pub fn url_segura(u: &str) -> bool {
    let u = u.trim();
    u.starts_with("https://") && !u.chars().any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>'))
}

/// Link de Discord válido (mismo patrón que la base).
pub fn es_link_discord(u: &str) -> bool {
    let l = u.trim().to_lowercase();
    let resto = match l.strip_prefix("https://") {
        Some(r) => r,
        None => return false,
    };
    let host = resto.split('/').next().unwrap_or("");
    let host = host.split_once('.').filter(|(a, b)| !a.is_empty() && (*b == "discord.com" || *b == "discordapp.com")).map(|(_, b)| b).unwrap_or(host);
    (host == "discord.com" || host == "discordapp.com") && resto.contains('/')
}

// ------------------------------------------------------------------ rangos de la legión

/// Mayúsculas, sin espacios, `°` ni `º`.
pub fn norm_rango(g: &str) -> String {
    g.to_uppercase().chars().filter(|c| !c.is_whitespace() && *c != '°' && *c != 'º').collect()
}

/// Posición en `RANGOS_LEGION` (de menor a mayor) o None.
pub fn indice_rango(g: &str) -> Option<usize> {
    let n = norm_rango(g);
    RANGOS_LEGION.iter().position(|r| norm_rango(r) == n)
}

pub fn categoria_de_rango(g: &str) -> Option<&'static str> {
    let n = norm_rango(g);
    CATEGORIA_POR_RANGO.iter().find(|(_, rs)| rs.iter().any(|r| norm_rango(r) == n)).map(|(c, _)| *c)
}

/// Rangos para desplegables: el mayor primero.
pub fn rangos_desc() -> impl Iterator<Item = &'static str> {
    RANGOS_LEGION.iter().rev().copied()
}

/// Rango web automático según rango in-game y élite.
pub fn rango_web_de(grado: &str, elite: &str) -> i32 {
    let g = norm_rango(grado);
    let cat = categoria_de_rango(grado);
    if g == "MRL" {
        7
    } else if cat == Some("comandantes") {
        6
    } else if g.starts_with("CPT") {
        5
    } else if cat == Some("oficiales") {
        4
    } else if cat == Some("suboficiales") {
        3
    } else if crate::config::es_elite(elite) {
        2
    } else {
        1
    }
}

/// En la Legión: de Sargento en adelante, o élites.
pub fn es_de_legion(grado: &str, elite: &str) -> bool {
    indice_rango(grado).map(|i| i >= indice_rango("SGT").unwrap()).unwrap_or(false) || crate::config::es_elite(elite)
}

/// Élite que no llega a Sargento.
pub fn es_elite_sin_sgt(grado: &str, elite: &str) -> bool {
    indice_rango(grado).map(|i| i < indice_rango("SGT").unwrap()).unwrap_or(true) && crate::config::es_elite(elite)
}

// ------------------------------------------------------------------ Steam

const BASE_STEAM: u64 = 76561197960265728;

/// `STEAM_X:Y:Z` o SteamID64 → SteamID64.
pub fn steam_a64(s: &str) -> Option<String> {
    let t = s.trim();
    if t.len() == 17 && t.starts_with("7656119") && t.chars().all(|c| c.is_ascii_digit()) {
        return Some(t.to_string());
    }
    let u = t.to_uppercase();
    let resto = u.strip_prefix("STEAM_")?;
    let mut p = resto.split(':');
    let x: u64 = p.next()?.parse().ok()?;
    let y: u64 = p.next()?.parse().ok()?;
    let z_txt = p.next()?;
    if p.next().is_some() || x > 5 || y > 1 || z_txt.is_empty() || z_txt.len() > 10 {
        return None;
    }
    let z: u64 = z_txt.parse().ok()?;
    Some((BASE_STEAM + z * 2 + y).to_string())
}

pub fn steam_desde64(s: &str) -> Option<String> {
    let t = s.trim();
    if !(t.len() == 17 && t.starts_with("7656119") && t.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let v: u64 = t.parse::<u64>().ok()?.checked_sub(BASE_STEAM)?;
    Some(format!("STEAM_0:{}:{}", v % 2, v / 2))
}

// ------------------------------------------------------------------ navegador

pub fn window() -> web_sys::Window {
    web_sys::window().expect("sin window")
}

pub fn storage_get(k: &str) -> Option<String> {
    window().local_storage().ok().flatten()?.get_item(k).ok().flatten()
}
pub fn storage_set(k: &str, v: &str) {
    if let Some(s) = window().local_storage().ok().flatten() {
        let _ = s.set_item(k, v);
    }
}

/// Descarga un archivo de texto (CSV con BOM UTF-8 para Excel).
pub fn descargar(nombre: &str, contenido: &str, tipo: &str) {
    use wasm_bindgen::JsCast;
    let partes = js_sys::Array::of1(&wasm_bindgen::JsValue::from_str(&format!("\u{feff}{contenido}")));
    let op = web_sys::BlobPropertyBag::new();
    op.set_type(tipo);
    let Ok(blob) = web_sys::Blob::new_with_str_sequence_and_options(&partes, &op) else { return };
    let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else { return };
    let doc = window().document().unwrap();
    if let Ok(a) = doc.create_element("a") {
        let a: web_sys::HtmlAnchorElement = a.unchecked_into();
        a.set_href(&url);
        a.set_download(nombre);
        a.click();
    }
    let _ = web_sys::Url::revoke_object_url(&url);
}

/// Celda CSV (separador `;`): entrecomilla si hace falta. `texto` = forzar texto en Excel (ids largos).
pub fn celda_csv(v: &str, texto: bool) -> String {
    let v = if texto && !v.is_empty() { format!("=\"{}\"", v.replace('"', "\"\"")) } else { v.to_string() };
    if v.contains(';') || v.contains('"') || v.contains('\n') {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v
    }
}

/// Copia texto al portapapeles.
pub fn copiar(texto: &str) {
    let _ = window().navigator().clipboard().write_text(texto);
}

pub fn ir_a(hash: &str) {
    let _ = window().location().set_hash(hash);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn steam() {
        assert_eq!(steam_a64("STEAM_0:1:123").as_deref(), Some("76561197960265975"));
        assert_eq!(steam_desde64("76561197960265975").as_deref(), Some("STEAM_0:1:123"));
        assert!(steam_a64("hola").is_none());
    }
    #[test]
    fn numeros() {
        assert_eq!(numero("3,5"), 3.5);
        assert_eq!(numero("abc"), 0.0);
        assert_eq!(formato_num(2.50), "2.5");
        assert_eq!(formato_num(3.0), "3");
    }
    #[test]
    fn rangos() {
        assert_eq!(rango_web_de("CMD B", ""), 6);
        assert_eq!(rango_web_de("CPT1", ""), 5);
        assert_eq!(rango_web_de("SDO", "ARC"), 2);
        assert!(es_de_legion("SGT", ""));
        assert!(!es_de_legion("CBO", ""));
        assert_eq!(mover_mes(2026, 12, 1), (2027, 1));
        assert_eq!(mover_mes(2026, 1, -1), (2025, 12));
    }
}

#[cfg(test)]
mod pruebas_zona {
    use super::*;

    fn en(s: &str) -> String {
        a_espana(DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)).format("%Y-%m-%d %H:%M").to_string()
    }

    #[test]
    fn horario_de_invierno_y_verano() {
        assert_eq!(en("2026-12-21T12:00:00Z"), "2026-12-21 13:00");
        assert_eq!(en("2026-07-01T12:00:00Z"), "2026-07-01 14:00");
        // 2026: cambia el 29 de marzo y el 25 de octubre a la 01:00 UTC
        assert_eq!(en("2026-03-29T00:59:00Z"), "2026-03-29 01:59");
        assert_eq!(en("2026-03-29T01:00:00Z"), "2026-03-29 03:00");
        assert_eq!(en("2026-10-25T00:59:00Z"), "2026-10-25 02:59");
        assert_eq!(en("2026-10-25T01:00:00Z"), "2026-10-25 02:00");
        // nochevieja: 23:30 UTC ya es año nuevo en España
        assert_eq!(en("2026-12-31T23:30:00Z"), "2027-01-01 00:30");
    }
}
