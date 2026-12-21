//! Lector de informes de Discord (parser) y recuento por persona. Mismo comportamiento que el original
//! (`js/app/ascensos.js`): las expresiones regulares son las mismas y se evalúan con el motor del navegador.
//!
//! Mejoras: liderazgos y subliderazgos cuentan una sola vez por informe (10.1.4); las fechas salen en hora de España.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{NaiveDate, TimeZone};
use js_sys::{JsString, RegExp};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use wasm_bindgen::JsValue;

use crate::config::{CATEGORIA_POR_RANGO, RANGOS_LEGION};
use crate::util::norm_rango;

// ------------------------------------------------------------------ expresiones regulares (motor de JS)

thread_local! {
    static RES: RefCell<HashMap<(&'static str, &'static str), RegExp>> = RefCell::new(HashMap::new());
}

fn re(p: &'static str, f: &'static str) -> RegExp {
    RES.with(|c| {
        let r = c.borrow_mut().entry((p, f)).or_insert_with(|| RegExp::new(p, f)).clone();
        r.set_last_index(0);
        r
    })
}

pub fn prueba(p: &'static str, f: &'static str, s: &str) -> bool {
    re(p, f).test(s)
}

/// Grupos del primer match (`[0]` = todo el match). None = no coincide.
pub fn grupos(p: &'static str, f: &'static str, s: &str) -> Option<Vec<Option<String>>> {
    let a = re(p, f).exec(s)?;
    Some((0..a.length()).map(|i| JsValue::from(a.get(i)).as_string()).collect())
}

fn g(v: &[Option<String>], i: usize) -> String {
    v.get(i).cloned().flatten().unwrap_or_default()
}

/// `s.replace(/p/f, rep)`
pub fn reemplazar(p: &'static str, f: &'static str, s: &str, rep: &str) -> String {
    JsString::from(s).replace_by_pattern(&re(p, f), rep).into()
}

/// Grupo 1 de todos los matches (`p` tiene que tener la bandera `g`).
fn todos_grupo1(p: &'static str, f: &'static str, s: &str) -> Vec<String> {
    let r = re(p, f);
    let mut out = vec![];
    while let Some(a) = r.exec(s) {
        out.push(JsValue::from(a.get(1)).as_string().unwrap_or_default());
        if JsValue::from(a.get(0)).as_string().map(|x| x.is_empty()).unwrap_or(true) {
            r.set_last_index(r.last_index() + 1);
        }
    }
    out
}

fn normalizar(s: &str, forma: &str) -> String {
    JsString::from(s).normalize(forma).into()
}

fn sin_diacriticos(s: &str) -> String {
    s.chars().filter(|c| !('\u{0300}'..='\u{036f}').contains(c)).collect()
}

// ------------------------------------------------------------------ textos

/// Letras "de fantasía" (🅿🅰🆁…, Ⓟ, 𝐏, ＰＡＲ…) → letras comunes, sin tildes.
pub fn letras_planas(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    for ch in t.chars() {
        let c = ch as u32;
        let base = match c {
            0x1F130..=0x1F149 => Some(c - 0x1F130),
            0x1F150..=0x1F169 => Some(c - 0x1F150),
            0x1F170..=0x1F189 => Some(c - 0x1F170),
            0x1F1E6..=0x1F1FF => Some(c - 0x1F1E6),
            _ => None,
        };
        match base {
            Some(n) => out.push(char::from(b'A' + n as u8)),
            None => out.push(ch),
        }
    }
    sin_diacriticos(&normalizar(&out, "NFKD"))
}

/// Sin tildes, minúsculas, espacios colapsados.
pub fn norm_nombre(s: &str) -> String {
    sin_diacriticos(&normalizar(s, "NFD")).to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `norm_nombre` y solo `[a-z0-9]`.
pub fn plano(s: &str) -> String {
    norm_nombre(s).chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect()
}

fn sin_tildes(s: &str) -> String {
    sin_diacriticos(&normalizar(s, "NFD")).to_lowercase()
}

// ------------------------------------------------------------------ glosario

pub struct ActividadAsc {
    pub clave: &'static str,
    pub titulo: &'static str,
    pub nombre: &'static str,
    /// Se muestra y cuenta como esta otra.
    pub como: Option<&'static str>,
    pub tipo: &'static str,
    /// Columna de Actividad BU donde suma.
    pub bu: Option<&'static str>,
    re: &'static str,
}

/// Se prueban en este orden: "ENTRENAMIENTO BU" antes que "ENTRENAMIENTO".
pub const ACTIVIDADES: [ActividadAsc; 8] = [
    ActividadAsc { clave: "ent_bu", titulo: "Registro de Entrenamiento BU", nombre: "Entrenamiento BU", como: None, tipo: "ent", bu: Some("ent_bu_part"), re: r"^ENTRENAMIENTO\s+(BU\b|B\.U|BLACK\s*-?\s*OUT)" },
    ActividadAsc { clave: "ent_21", titulo: "Registro de Entrenamiento", nombre: "Entrenamiento 21st", como: None, tipo: "ent", bu: None, re: r"^ENTRENAMIENTO\b" },
    ActividadAsc { clave: "cap_asalto", titulo: "Registro de Capacitación Asalto", nombre: "Capacitación élite · Asalto", como: Some("ent_21"), tipo: "ent", bu: None, re: r"^CAPACITACION\s+(DE\s+)?ASALTO\b" },
    ActividadAsc { clave: "cap_apoyo", titulo: "Registro de Capacitación Apoyo", nombre: "Capacitación élite · Apoyo", como: Some("ent_21"), tipo: "ent", bu: None, re: r"^CAPACITACION\s+(DE\s+)?APOYO\b" },
    ActividadAsc { clave: "cap_recon", titulo: "Registro de Capacitación Reconocimiento", nombre: "Capacitación élite · Reconocimiento", como: Some("ent_21"), tipo: "ent", bu: None, re: r"^CAPACITACION\s+(DE\s+)?RECON" },
    ActividadAsc { clave: "minirol", titulo: "Registro de Minirol", nombre: "Minirol", como: None, tipo: "minirol", bu: None, re: r"^MINI\s*-?\s*ROL" },
    ActividadAsc { clave: "mision", titulo: "Registro de Misión", nombre: "Misión", como: None, tipo: "mision", bu: Some("misiones"), re: r"^MISION\b" },
    ActividadAsc { clave: "rol_pj", titulo: "Registro de Operativo", nombre: "Rol de PJ", como: None, tipo: "rol_pj", bu: None, re: r"^OPERATIVO\b" },
];

pub fn actividad(clave: &str) -> Option<&'static ActividadAsc> {
    ACTIVIDADES.iter().find(|a| a.clave == clave)
}
/// Las capacitaciones se muestran y cuentan como Entrenamiento 21st.
pub fn visible(clave: &str) -> &str {
    actividad(clave).and_then(|a| a.como).unwrap_or(clave)
}
pub fn nombre_actividad(clave: &str) -> &'static str {
    actividad(visible(clave)).map(|a| a.nombre).unwrap_or("")
}
pub fn nombre_col_bu(c: &str) -> &'static str {
    match c {
        "misiones" => "Misiones",
        "ent_bu_part" => "Ent. BU participante",
        _ => "",
    }
}

/// Tipos de actividad del recuento: (clave, nombre, plural).
pub const TIPOS: [(&str, &str, &str); 6] = [
    ("ent", "Entrenamiento", "Entrenamientos"),
    ("mision", "Misión", "Misiones"),
    ("minirol", "Minirol", "Miniroles"),
    ("rol_pj", "Rol de PJ", "Roles de PJ"),
    ("cap", "Capacitación", "Capacitaciones"), // revisiones viejas: ahora cuenta como Entrenamiento
    ("otro", "Otra actividad", "Otras"),
];
/// Siempre se muestran, aunque estén en cero.
pub const COLUMNAS_FIJAS: [&str; 4] = ["ent", "mision", "minirol", "rol_pj"];

pub fn tipo(clave: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    TIPOS.iter().find(|t| t.0 == clave)
}
pub fn indice_tipo(clave: &str) -> usize {
    TIPOS.iter().position(|t| t.0 == clave).unwrap_or(usize::MAX)
}

/// Grupos que se pueden contar: (clave, título). Sargento en adelante nunca cuenta.
pub const GRUPOS: [(&str, &str); 2] = [("soldados", "Soldados"), ("cabos", "Cabos")];

pub fn rangos_grupo(g: &str) -> &'static [&'static str] {
    CATEGORIA_POR_RANGO.iter().find(|(c, _)| *c == g).map(|(_, r)| *r).unwrap_or(&[])
}

/// Revisiones guardadas antes (un solo tipo para todos los informes): (clave, título, grupos).
pub const REVISIONES: [(&str, &str, &[&str]); 2] = [("soldados", "Soldados", &["soldados"]), ("tropa", "Soldados y Cabos", &["soldados", "cabos"])];

pub fn titulo_revision(r: &str) -> String {
    REVISIONES.iter().find(|x| x.0 == r).map(|x| x.1.to_string()).unwrap_or_else(|| r.to_string())
}

pub fn rangos_de_grupos(grupos: &[String]) -> HashSet<String> {
    grupos.iter().flat_map(|g| rangos_grupo(g).iter().map(|r| norm_rango(r))).collect()
}

pub fn texto_grupos(g: &[String]) -> String {
    GRUPOS.iter().filter(|(k, _)| g.iter().any(|x| x == k)).map(|(_, t)| *t).collect::<Vec<_>>().join(" y ")
}

pub fn es_link_valido(l: &str) -> bool {
    prueba(r"^https:\/\/([a-z]+\.)?(discord\.com|discordapp\.com)\/channels\/\S+$", "i", l)
}

// ------------------------------------------------------------------ informes guardados

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InformeAsc {
    pub titulo: String,
    pub link: String,
    pub actividad: String,
    pub tipo: String,
    pub cuenta: Vec<String>,
    pub texto: String,
}

fn txt(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn num(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().map(|x| x as i64).unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<f64>().map(|x| x as i64).unwrap_or(0),
        Some(Value::Bool(true)) => 1,
        _ => 0,
    }
}

/// Informe de una revisión guardada (tolera los formatos viejos).
pub fn informe_de(v: &Value) -> InformeAsc {
    InformeAsc {
        titulo: txt(v, "titulo"),
        link: txt(v, "link"),
        actividad: txt(v, "actividad"),
        tipo: txt(v, "tipo"),
        cuenta: v.get("cuenta").and_then(|c| c.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
        texto: txt(v, "texto"),
    }
}

/// Actividad de un informe cargado (los guardados antes solo tienen el tipo).
pub fn actividad_informe(inf: &InformeAsc) -> String {
    if actividad(&inf.actividad).is_some() {
        return inf.actividad.clone();
    }
    if inf.tipo == "ent" || inf.tipo == "cap" {
        return if es_titulo_bu(&inf.titulo) {
            "ent_bu".into()
        } else if inf.tipo == "ent" {
            "ent_21".into()
        } else {
            String::new()
        };
    }
    if actividad(&inf.tipo).is_some() {
        inf.tipo.clone()
    } else {
        String::new()
    }
}

pub fn grupos_de_informe(inf: &InformeAsc, revision: &str) -> Vec<String> {
    if !inf.cuenta.is_empty() {
        return inf.cuenta.clone();
    }
    REVISIONES.iter().find(|x| x.0 == revision).map(|x| x.2.iter().map(|s| s.to_string()).collect()).unwrap_or_else(|| vec!["soldados".into()])
}

pub fn es_titulo_bu(t: &str) -> bool {
    prueba(r"\bBU\b|BLACK\s*-?\s*OUT", "i", &letras_planas(t))
}

// ------------------------------------------------------------------ fechas

/// Fecha (en España) de un mensaje de Discord a partir de su link (el id del mensaje lleva la fecha adentro).
pub fn fecha_de_link(link: &str) -> Option<NaiveDate> {
    let m = grupos(r"\/(\d{15,22})\/?$", "", link.trim())?;
    let id: u128 = g(&m, 1).parse().ok()?;
    let ms = (id >> 22) + 1_420_070_400_000;
    if ms > 8_640_000_000_000_000 {
        return None;
    }
    let t = chrono::Utc.timestamp_millis_opt(ms as i64).single()?;
    Some(crate::util::a_espana(t).date())
}

/// Lo que va entre corchetes del título: `[LUGAR | FECHA]`. `referencia` = para completar el año.
pub fn lugar_fecha(titulo: &str, referencia: NaiveDate) -> (String, Option<NaiveDate>) {
    use chrono::Datelike;
    let dentro = grupos(r"\[([^\]]*)\]", "", titulo).map(|m| g(&m, 1)).unwrap_or_default();
    let partes: Vec<String> = dentro.split('|').map(|x| x.trim().to_string()).collect();
    let donde = if partes.len() > 1 { partes[1..].join(" ") } else { partes.first().cloned().unwrap_or_default() };
    let mut fecha = None;
    if let Some(f) = grupos(r"(\d{1,2})\s*[\/.\-]\s*(\d{1,2})(?:\s*[\/.\-]\s*(\d{4}|\d{2}))?", "", &donde) {
        let dia: u32 = g(&f, 1).parse().unwrap_or(0);
        let mes: u32 = g(&f, 2).parse().unwrap_or(0);
        let a3 = g(&f, 3);
        let mut anio: i32 = if a3.is_empty() {
            referencia.year()
        } else {
            let a: i32 = a3.parse().unwrap_or(0);
            if a < 100 { 2000 + a } else { a }
        };
        // Sin año: en enero, "30/12" es del año anterior.
        if a3.is_empty() {
            if let Some(d) = NaiveDate::from_ymd_opt(anio, mes, dia) {
                if (d - referencia).num_days() > 60 {
                    anio -= 1;
                }
            }
        }
        fecha = NaiveDate::from_ymd_opt(anio, mes, dia);
    }
    (if partes.len() > 1 { partes[0].clone() } else { String::new() }, fecha)
}

/// Fecha de la actividad: la del título; si no se entiende, la del link; si no, `por_defecto` u hoy.
pub fn fecha_informe(inf: &InformeAsc, por_defecto: Option<NaiveDate>) -> NaiveDate {
    let del_link = fecha_de_link(&inf.link).or(por_defecto).unwrap_or_else(crate::util::hoy);
    lugar_fecha(&inf.titulo, del_link).1.unwrap_or(del_link)
}

// ------------------------------------------------------------------ renglones

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Linea {
    pub grado: String,
    pub nombre: String,
    /// "lider" | "sub" | ""
    pub rol: String,
    /// Otro nombre con el que estuvo (lo que va entre paréntesis y no es un rol).
    pub alias: String,
}

fn sufijo_rango(t: &str) -> Option<&'static str> {
    let x: String = letras_planas(t).to_uppercase().chars().filter(|c| !matches!(c, '°' | 'º' | '.' | '[' | ']' | '(' | ')')).collect();
    match x.as_str() {
        "M" | "MY" | "MYR" | "MAY" | "MAYOR" => Some("M"),
        "1" | "1RO" | "1ERO" | "1ER" | "1RA" | "PRIMERO" => Some("1"),
        "2" | "2DO" | "2DA" | "SEGUNDO" => Some("2"),
        "B" => Some("B"),
        _ => None,
    }
}

fn token_rango(t: &str) -> String {
    letras_planas(t).to_uppercase().chars().filter(|c| !matches!(c, '°' | 'º' | '.' | '[' | ']' | '(' | ')' | '<' | '>')).collect()
}

/// Rango al principio de una lista de palabras → (grado, palabras usadas).
fn rango_inicial(partes: &[&str]) -> Option<(String, usize)> {
    let primera = partes.first()?;
    let base = token_rango(primera);
    let busca = |n: &str| RANGOS_LEGION.iter().find(|r| norm_rango(r) == n).map(|r| r.to_string());
    if partes.len() > 1 {
        if let Some(suf) = sufijo_rango(partes[1]) {
            if let Some(r) = busca(&format!("{base}{suf}")) {
                return Some((r, 2));
            }
        }
    }
    busca(&base).map(|r| (r, 1))
}

const RE_ROL_FINAL: &str = r"\s(sub\s*-?\s*l[ií]der|l[ií]der|(primero|segundo|1\s*(ero|ro|er|°|º)?|2\s*(do|°|º)?)\s+al\s+mando)\s*$";

/// Saca el rol escrito al final de un texto libre ("Taitus - Lider", "Isagi Sub lider").
fn separar_rol_final(t: &str) -> (String, String) {
    let mut base = t.to_string();
    let mut rol = String::new();
    if let Some(m) = grupos(r"\s[-–—:|]\s(.*)$", "", &base) {
        rol.push(' ');
        rol.push_str(&g(&m, 1));
        let todo = g(&m, 0);
        base.truncate(base.len().saturating_sub(todo.len()));
    }
    if let Some(m) = grupos(RE_ROL_FINAL, "i", &base) {
        let todo = g(&m, 0);
        rol.push(' ');
        rol.push_str(&todo);
        base.truncate(base.len().saturating_sub(todo.len()));
    }
    (base, rol)
}

fn limpiar_nombre(t: &str) -> String {
    let s = reemplazar(r"[<>\[\]]", "g", t, " ");
    let s = reemplazar(r"^[\s\-–—:|.,*_~]+|[\s\-–—:|.,*_~]+$", "g", &s, "");
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// "Sub-Lider", "Segundo al mando", "2do al mando" → sub · "Lider", "Primero al mando", "1ero al mando" → lider.
pub fn rol_ascenso(t: &str) -> &'static str {
    let s = sin_tildes(t);
    if prueba(r"sub\s*-?\s*lider|co\s*-?\s*lider|segundo\s+al\s+mando|2\s*(do|da|°|º|o)?\s+al\s+mando", "", &s) {
        "sub"
    } else if prueba(r"lider|leader|primero\s+al\s+mando|1\s*(ero|ro|er|°|º|o)?\s+al\s+mando", "", &s) {
        "lider"
    } else {
        ""
    }
}

/// Lee un renglón de participante. Acepta, entre otros:
/// `<SDO2 Taitus> (Lider)`, `SGT MYR Mordecai`, `CBO 1° Elen`, `[CBO1] <Isagi> Sub lider`, `[SDO] Clover - 2do al mando`.
pub fn leer_renglon(l: &str) -> Option<Linea> {
    let s = reemplazar(r"^[\s•·*>\-–—]+", "", l, "").trim().to_string();
    // Entre paréntesis puede venir el rol (Líder) o el otro nombre con el que estuvo: "Scope (Keller)".
    let parens: Vec<String> = todos_grupo1(r"\(([^)]*)\)", "g", &s).into_iter().map(|x| x.trim().to_string()).collect();
    let mut rol_txt = parens.join(" ");
    let alias = parens.iter().filter(|x| !x.is_empty() && rol_ascenso(x).is_empty()).cloned().collect::<Vec<_>>().join(" ").trim().to_string();
    let s = reemplazar(r"\([^)]*\)", "g", &s, " ").split_whitespace().collect::<Vec<_>>().join(" ");
    let mut grado: Option<String> = None;
    let mut nombre = String::new();
    if let Some(m) = grupos(r"^\[([^\]]+)\]\s*<([^>]+)>(.*)$", "", &s) {
        let p1 = g(&m, 1);
        let partes: Vec<&str> = p1.split_whitespace().collect();
        grado = rango_inicial(&partes).map(|x| x.0);
        nombre = g(&m, 2);
        rol_txt.push(' ');
        rol_txt.push_str(&g(&m, 3));
    } else if let Some(m) = grupos(r"^\[([^\]]+)\]\s*(.*)$", "", &s) {
        let p1 = g(&m, 1);
        let partes: Vec<&str> = p1.split_whitespace().collect();
        grado = rango_inicial(&partes).map(|x| x.0);
        let (b, r) = separar_rol_final(&g(&m, 2));
        nombre = b;
        rol_txt.push_str(&r);
    } else {
        let cuerpo = if let Some(a) = grupos(r"^<([^>]+)>(.*)$", "", &s) {
            rol_txt.push(' ');
            rol_txt.push_str(&g(&a, 2));
            g(&a, 1)
        } else {
            let (b, r) = separar_rol_final(&s);
            rol_txt.push_str(&r);
            b
        };
        let cuerpo = cuerpo.replace(['<', '>'], " ");
        let partes: Vec<&str> = cuerpo.split_whitespace().collect();
        if let Some((gr, usadas)) = rango_inicial(&partes) {
            grado = Some(gr);
            nombre = partes[usadas..].join(" ");
        }
    }
    let nombre = limpiar_nombre(&nombre);
    let grado = grado?;
    if nombre.is_empty() {
        return None;
    }
    Some(Linea { grado, nombre, rol: rol_ascenso(&rol_txt).to_string(), alias: limpiar_nombre(&alias) })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Leido {
    pub titulo: String,
    /// Clave del glosario ("" = no está).
    pub actividad: String,
    pub lineas: Vec<Linea>,
    pub no_leidas: Vec<String>,
}

/// Actividad según el título del informe: "REGISTRO DE <ACTIVIDAD> [LUGAR | FECHA]". Solo valen los del glosario.
pub fn actividad_de_titulo(titulo: &str) -> String {
    let t = grupos(r"REGISTRO\s+DE\s+([^\[]*)", "", &letras_planas(titulo).to_uppercase()).map(|m| g(&m, 1).trim().to_string()).unwrap_or_default();
    ACTIVIDADES.iter().find(|a| prueba(a.re, "", &t)).map(|a| a.clave.to_string()).unwrap_or_default()
}

/// Lee el mensaje completo de un informe (o solo la lista de participantes).
pub fn leer_informe(texto: &str) -> Leido {
    let todas: Vec<String> = texto.split('\n').map(|x| x.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}').to_string()).collect();
    // Título: el renglón "REGISTRO DE …"; si no, el primero del primer bloque de código; si no, el primer renglón con texto.
    let mut titulo = todas.iter().find(|x| prueba(r"REGISTRO\s+DE\s", "i", &letras_planas(x))).cloned().unwrap_or_default();
    if titulo.is_empty() {
        for (i, x) in todas.iter().enumerate() {
            if x.starts_with("```") {
                let resto = reemplazar(r"```$", "", &reemplazar(r"^```\w*\s*", "", x, ""), "").trim().to_string();
                if !resto.is_empty() {
                    titulo = resto;
                    break;
                }
                if let Some(sig) = todas[i + 1..].iter().find(|y| !y.is_empty() && !y.starts_with("```")) {
                    titulo = reemplazar(r"```$", "", sig, "").trim().to_string();
                    break;
                }
            }
        }
    }
    if titulo.is_empty() {
        titulo = todas.iter().find(|x| !x.is_empty() && !x.starts_with('<') && !prueba(r"^(#|\*\*|[-+]|━)", "", x)).cloned().unwrap_or_default();
    }
    let titulo = reemplazar(r"[*_`#]", "g", &reemplazar(r"^```\w*\s+", "", &titulo, ""), "").trim().to_string();

    // Participantes: lo que viene después de "PARTICIPANTES" hasta que cierra el bloque; si no hay ese título, todos.
    let i_part = todas.iter().position(|x| prueba("PARTICIPANTES", "i", &letras_planas(x)));
    let candidatas: Vec<&String> = match i_part {
        Some(ip) => {
            let mut c: Vec<&String> = vec![];
            for x in &todas[ip + 1..] {
                if x.starts_with("```") {
                    break;
                }
                // otra sección decorada después de la lista (━━ OBSERVACIONES ━━, ## ..., **...**)
                if c.iter().any(|y| !y.is_empty()) && prueba(r"^(#{1,3}\s|\*\*|━|═|─{3}|-{3})", "", x) && leer_renglon(x).is_none() {
                    break;
                }
                c.push(x);
            }
            c
        }
        None => todas.iter().collect(),
    };
    let parece_lista = |x: &str| prueba(r"^(<[^@#:!]|\[)", "", x);
    let mut lineas = vec![];
    let mut no_leidas = vec![];
    for l in candidatas {
        if l.is_empty() || prueba(r"^<[@#:!]", "", l) {
            continue; // menciones de Discord
        }
        if !prueba(r"[\p{L}\p{N}]", "u", &letras_planas(l)) {
            continue; // renglones solo decorativos
        }
        match leer_renglon(l) {
            Some(r) => lineas.push(r),
            None if i_part.is_some() || parece_lista(l) => no_leidas.push(l.clone()),
            None => {}
        }
    }
    let actividad = actividad_de_titulo(&titulo);
    Leido { titulo, actividad, lineas, no_leidas }
}

// ------------------------------------------------------------------ recuento

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Era {
    pub n: String,
    pub id: i64,
}

/// Una persona del resultado de una revisión.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PersonaAsc {
    pub k: String,
    pub nombre: String,
    pub grado: String,
    pub por: BTreeMap<String, i64>,
    pub actividades: i64,
    pub lider: i64,
    pub sub: i64,
    pub informes: Vec<usize>,
    /// Nombres viejos confirmados: con qué nombre figuraba y de quién es.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub era: Vec<Era>,
}

impl PersonaAsc {
    pub fn recalcular(&mut self) {
        self.actividades = self.por.values().sum();
    }
    pub fn por(&self, t: &str) -> i64 {
        self.por.get(t).copied().unwrap_or(0)
    }
}

/// Clave al azar de 7 letras (como `Math.random().toString(36).slice(2, 9)`).
pub fn clave_nueva() -> String {
    const L: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    (0..7).map(|_| L[(js_sys::Math::random() * 36.0) as usize % 36] as char).collect()
}

/// Persona de una revisión guardada (las viejas no tienen desglose por tipo).
pub fn persona_de(v: &Value) -> PersonaAsc {
    let mut p = PersonaAsc {
        k: txt(v, "k"),
        nombre: txt(v, "nombre"),
        grado: txt(v, "grado"),
        lider: num(v.get("lider")),
        sub: num(v.get("sub")),
        informes: v.get("informes").and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|x| x.as_u64().map(|n| n as usize)).collect()).unwrap_or_default(),
        era: v.get("era").and_then(|x| serde_json::from_value(x.clone()).ok()).unwrap_or_default(),
        ..Default::default()
    };
    if p.k.is_empty() {
        p.k = clave_nueva();
    }
    match v.get("por").and_then(|x| x.as_object()) {
        Some(o) => {
            for (k, x) in o {
                p.por.insert(k.clone(), num(Some(x)));
            }
        }
        None => {
            p.por.insert("otro".into(), num(v.get("actividades")));
        }
    }
    p.recalcular();
    p
}

/// Recuento por persona. `leidos[i]` = `leer_informe(informes[i].texto)`.
pub fn recontar(informes: &[InformeAsc], leidos: &[Leido], revision: &str) -> Vec<PersonaAsc> {
    let mut orden: Vec<String> = vec![];
    let mut personas: HashMap<String, PersonaAsc> = HashMap::new();
    // Liderazgos ya contados por (persona, informe): un nombre repetido en el mismo informe no suma dos veces.
    let mut roles: HashSet<(String, usize, &'static str)> = HashSet::new();
    for (i, (inf, leido)) in informes.iter().zip(leidos).enumerate() {
        let rangos = rangos_de_grupos(&grupos_de_informe(inf, revision));
        let tipo = if inf.tipo.is_empty() { "otro".to_string() } else { inf.tipo.clone() };
        for l in &leido.lineas {
            if !rangos.contains(&norm_rango(&l.grado)) {
                continue;
            }
            let k = norm_nombre(&l.nombre);
            let p = personas.entry(k.clone()).or_insert_with(|| {
                orden.push(k.clone());
                PersonaAsc { k: clave_nueva(), nombre: l.nombre.clone(), grado: l.grado.clone(), ..Default::default() }
            });
            p.grado = l.grado.clone();
            if !p.informes.contains(&i) {
                p.informes.push(i);
                *p.por.entry(tipo.clone()).or_insert(0) += 1;
                p.actividades += 1;
            }
            if l.rol == "lider" && roles.insert((k.clone(), i, "lider")) {
                p.lider += 1;
            }
            if l.rol == "sub" && roles.insert((k.clone(), i, "sub")) {
                p.sub += 1;
            }
        }
    }
    orden.into_iter().filter_map(|k| personas.remove(&k)).collect()
}

/// Tipos con columna: los fijos y los que alguien tiene.
pub fn tipos_usados(personas: &[PersonaAsc]) -> Vec<&'static str> {
    TIPOS.iter().map(|t| t.0).filter(|t| COLUMNAS_FIJAS.contains(t) || personas.iter().any(|p| p.por(t) != 0)).collect()
}

/// Distancia de edición (para sugerir nombres parecidos). 9 si los largos difieren en más de 3.
pub fn distancia(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > 3 {
        return 9;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1]));
        }
        prev = cur;
    }
    prev[b.len()]
}

pub fn clave_par(a: &str, b: &str) -> String {
    let mut v = [a, b];
    v.sort();
    v.join("|")
}

/// Pares (i, j) de personas con nombres parecidos que no se descartaron.
pub fn posibles_duplicados(personas: &[PersonaAsc], descartados: &HashSet<String>) -> Vec<(usize, usize)> {
    let normas: Vec<(String, String)> = personas.iter().map(|p| {
        let n = norm_nombre(&p.nombre);
        let s: String = n.chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect();
        (n, s)
    }).collect();
    let mut res = vec![];
    for i in 0..personas.len() {
        for j in i + 1..personas.len() {
            let ((a, sa), (b, sb)) = (&normas[i], &normas[j]);
            if a.is_empty() || b.is_empty() || descartados.contains(&clave_par(&personas[i].k, &personas[j].k)) {
                continue;
            }
            let (corto, largo) = if sa.len() <= sb.len() { (sa, sb) } else { (sb, sa) };
            let minimo = sa.len().min(sb.len());
            let parecido = sa == sb
                || (corto.len() >= 3 && (largo.starts_with(corto.as_str()) || a.split(' ').any(|w| w == b) || b.split(' ').any(|w| w == a)))
                || (minimo >= 3 && distancia(sa, sb) <= if minimo >= 7 { 2 } else { 1 });
            if parecido {
                res.push((i, j));
            }
        }
    }
    res
}
