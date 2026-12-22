//! Configuración del panel (equivalente a `js/config.js` del original).
//! La conexión a Supabase NO va acá: se lee en tiempo de ejecución de `config.json`.

pub const NOMBRE_SITIO: &str = "Panel de control 21st";

/// Rangos de cuenta (rango web), 0 a 8.
pub const RANGOS: [&str; 9] = [
    "Pendiente de aprobación",
    "Invitado",
    "Élite",
    "Sub-Oficial",
    "Oficial",
    "Capitán",
    "Comandante",
    "Mariscal",
    "Administrador Web",
];
pub const RANGO_ADMIN: i32 = 8;
pub const RANGO_USA_BLOQUEADAS: i32 = 7;

pub fn nombre_rango(r: i32) -> String {
    RANGOS
        .get(r.max(0) as usize)
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("Rango {r}"))
}

/// Rangos de la legión, de MENOR a MAYOR.
pub const RANGOS_LEGION: [&str; 23] = [
    "SDO", "SDO2", "SDO1", "CBO", "CBO2", "CBO1", "CBOM", "SGT", "SGT2", "SGT1", "SGTM", "STTE", "TTE",
    "TTE2", "TTE1", "CPT", "CPT1", "CPTM", "CMD", "CMD1", "CMDM", "CMD B", "MRL",
];
/// true = el rango más alto arriba.
pub const RANGO_MAYOR_PRIMERO: bool = true;

/// Categoría de cada rango.
pub const CATEGORIA_POR_RANGO: [(&str, &[&str]); 5] = [
    ("soldados", &["SDO", "SDO2", "SDO1"]),
    ("cabos", &["CBO", "CBO2", "CBO1", "CBOM"]),
    ("suboficiales", &["SGT", "SGT2", "SGT1", "SGTM"]),
    ("oficiales", &["STTE", "TTE", "TTE2", "TTE1", "CPT", "CPT1", "CPTM"]),
    ("comandantes", &["CMD", "CMD1", "CMDM", "CMD B", "MRL"]),
];

/// Élites (abreviatura, nombre completo).
pub const ELITES: [(&str, &str); 4] = [
    ("RNE", "Reconocimiento Élite"),
    ("ASE", "Asalto Élite"),
    ("APE", "Apoyo Élite"),
    ("ARC", "ARC"),
];
pub fn nombre_elite(e: &str) -> Option<&'static str> {
    ELITES.iter().find(|(k, _)| *k == e).map(|(_, v)| *v)
}
pub fn es_elite(e: &str) -> bool {
    nombre_elite(e).is_some()
}

/// Nombres icónicos disponibles (cada uno lo tiene un solo miembro).
pub const ICONICOS: [&str; 21] = [
    "Bacara", "Blackout", "Keller", "Jet", "Levet", "Ki Adi Mundi", "Yarael Poof", "Mark", "Pluto", "Etal",
    "RaceTrack", "Mustang", "Spark", "Ridge", "Finn", "Contrail", "Sixseed", "Stance", "Mace Windu", "Niner",
    "Trigger",
];

/// Categorías de miembros, en orden de listado: (clave, título, oculta en "Miembros de la legión").
pub const CATEGORIAS_MIEMBRO: [(&str, &str, bool); 5] = [
    ("comandantes", "Comandantes", false),
    ("oficiales", "Oficiales", false),
    ("suboficiales", "Suboficiales", false),
    ("cabos", "Cabos", true),
    ("soldados", "Soldados", true),
];
pub fn titulo_categoria(c: &str) -> &'static str {
    CATEGORIAS_MIEMBRO.iter().find(|x| x.0 == c).map(|x| x.1).unwrap_or("")
}
pub fn indice_categoria(c: &str) -> usize {
    CATEGORIAS_MIEMBRO.iter().position(|x| x.0 == c).unwrap_or(usize::MAX)
}

// ------------------------------------------------------------------ planillas (registros de actividad)

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TipoCol {
    Numero,
    Texto,
    Calculada,
}

#[derive(Clone, Copy, Debug)]
pub struct Columna {
    pub clave: &'static str,
    pub nombre: &'static str,
    pub tipo: TipoCol,
    /// Calculada con resultado numérico.
    pub numerica: bool,
    /// Valores sugeridos para columnas de texto.
    pub opciones: &'static [&'static str],
}

const fn num(clave: &'static str, nombre: &'static str) -> Columna {
    Columna { clave, nombre, tipo: TipoCol::Numero, numerica: true, opciones: &[] }
}
const fn txt(clave: &'static str, nombre: &'static str, opciones: &'static [&'static str]) -> Columna {
    Columna { clave, nombre, tipo: TipoCol::Texto, numerica: false, opciones }
}
const fn calc(clave: &'static str, nombre: &'static str, numerica: bool) -> Columna {
    Columna { clave, nombre, tipo: TipoCol::Calculada, numerica, opciones: &[] }
}

#[derive(Clone, Copy, Debug)]
pub struct SeccionPlanilla {
    pub valores: &'static [&'static str],
    pub titulo: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct Planilla {
    pub id: &'static str,
    pub titulo: &'static str,
    /// Categorías de miembros que aparecen.
    pub incluye: &'static [&'static str],
    pub columnas: &'static [Columna],
    /// Solo miembros con élite (ARC, RNE, ASE, APE).
    pub solo_elites: bool,
    /// Cada mes tiene su lista de nombres (`_plantel`), ver spec de planillas.
    pub plantel: bool,
    /// Columna fija con la fecha de ingreso del miembro.
    pub fija_fecha_ingreso: bool,
    /// Tablas chicas por especialización (Élites). Vacío = una sola tabla.
    pub secciones: &'static [SeccionPlanilla],
}

pub const PLANILLAS: [Planilla; 4] = [
    Planilla {
        id: "oficiales",
        titulo: "Oficiales y Comandantes",
        incluye: &["comandantes", "oficiales"],
        columnas: &[
            num("ents_21", "Ents 21st"),
            num("ents_esp", "Cap. élite"),
            num("ents_bu", "Ents BU"),
            num("roles_pj", "Rol PJ"),
            num("minirol", "Minirol"),
            num("try_bu", "Org. Try BU"),
            num("try_esp", "Try especialización"),
            num("try_21", "Try 21st"),
            calc("act_total", "Act. total", true),
            calc("requisitos", "Requisitos", false),
            txt("aclaraciones", "Inactividades", &[]),
        ],
        solo_elites: false,
        plantel: false,
        fija_fecha_ingreso: false,
        secciones: &[],
    },
    Planilla {
        id: "suboficiales",
        titulo: "Suboficiales",
        incluye: &["suboficiales"],
        columnas: &[
            num("ents_21", "Ents 21st"),
            num("ents_esp", "Cap. élite"),
            num("ents_bu", "Ents BU"),
            num("roles_pj", "Roles PJ"),
            num("minirol", "Miniroles"),
            num("try_esp", "Try especialización"),
            num("try_21", "Try legión"),
            calc("act_total", "Act. total", true),
            calc("requisitos", "Requisitos", false),
            txt("aclaraciones", "Inactividades", &[]),
        ],
        solo_elites: false,
        plantel: false,
        fija_fecha_ingreso: false,
        secciones: &[],
    },
    Planilla {
        id: "elites",
        titulo: "Élites",
        incluye: &["comandantes", "oficiales", "suboficiales", "cabos", "soldados"],
        columnas: &[num("n_cap", "N° cap."), num("n_trys", "N° trys"), txt("inactividad", "Inactividades", &[])],
        solo_elites: true,
        plantel: false,
        fija_fecha_ingreso: false,
        secciones: &[
            SeccionPlanilla { valores: &["ARC", "RNE"], titulo: "Reconocimientos Élites" },
            SeccionPlanilla { valores: &["ASE"], titulo: "Asaltos Élites" },
            SeccionPlanilla { valores: &["APE"], titulo: "Apoyos Élites" },
        ],
    },
    Planilla {
        id: "bu",
        titulo: "BU",
        incluye: &["comandantes", "oficiales", "suboficiales", "cabos", "soldados"],
        columnas: &[
            num("misiones", "Misiones"),
            num("ent_bu_ent", "Ent. BU entrenador"),
            num("ent_bu_part", "Ent. BU participante"),
            num("try_ayuda", "Try BU ayudas"),
            num("try_org", "Try BU organizador"),
            calc("total", "Total", true),
            txt("act_check", "Act. check", &["SI", "NO", "N/A"]),
            txt("inactividad", "Inactividad", &["SI", "NO"]),
            num("advertencias", "Advertencias"),
            txt("expulsion", "Expulsión", &["SI", "NO"]),
        ],
        solo_elites: false,
        plantel: true,
        fija_fecha_ingreso: true,
        secciones: &[],
    },
];

pub fn planilla(id: &str) -> Option<&'static Planilla> {
    PLANILLAS.iter().find(|p| p.id == id)
}

/// Resultado de una columna calculada.
#[derive(Clone, Debug, PartialEq)]
pub enum ValorCalc {
    Numero(f64),
    Texto(String),
}

/// `requisito(total, ascenso, minimo)` del original.
pub fn requisito(total: f64, ascenso: f64, minimo: f64) -> &'static str {
    if total >= ascenso {
        "✅ Cumple"
    } else if total >= minimo {
        "🟨 Mínimo"
    } else {
        "❌ No cumple"
    }
}

/// Comandantes en adelante no necesitan cumplir mínimos, salvo que sean ARC.
pub fn exento_minimos(grado: &str, categoria: &str, elite: &str) -> bool {
    if elite == "ARC" {
        return false;
    }
    let g = crate::util::norm_rango(grado);
    if !g.is_empty() {
        CATEGORIA_POR_RANGO[4].1.iter().any(|x| crate::util::norm_rango(x) == g)
    } else {
        categoria == "comandantes"
    }
}

/// Calcula una columna calculada. `v(clave)` = valor numérico de otra columna de la fila.
pub fn calcular(
    planilla: &str,
    clave: &str,
    v: &dyn Fn(&str) -> f64,
    grado: &str,
    categoria: &str,
    elite: &str,
) -> Option<ValorCalc> {
    let suma = |cs: &[&str]| cs.iter().map(|c| v(c)).sum::<f64>();
    match (planilla, clave) {
        ("oficiales", "act_total") => {
            Some(ValorCalc::Numero(suma(&["ents_21", "ents_esp", "ents_bu", "roles_pj", "minirol", "try_bu"])))
        }
        ("suboficiales", "act_total") => {
            Some(ValorCalc::Numero(suma(&["ents_21", "ents_esp", "ents_bu", "roles_pj", "minirol"])))
        }
        ("oficiales" | "suboficiales", "requisitos") => {
            if exento_minimos(grado, categoria, elite) {
                Some(ValorCalc::Texto("⚪ Exento".into()))
            } else {
                let total = match calcular(planilla, "act_total", v, grado, categoria, elite) {
                    Some(ValorCalc::Numero(n)) => n,
                    _ => 0.0,
                };
                Some(ValorCalc::Texto(requisito(total, 7.0, 3.0).into()))
            }
        }
        ("bu", "total") => {
            Some(ValorCalc::Numero(suma(&["misiones", "ent_bu_ent", "ent_bu_part", "try_ayuda", "try_org"])))
        }
        _ => None,
    }
}

// ------------------------------------------------------------------ calendario

#[derive(Clone, Copy, Debug)]
pub struct TipoEvento {
    pub nombre: &'static str,
    pub corto: &'static str,
    pub color: &'static str,
    /// Color del texto si el fondo es claro.
    pub texto: &'static str,
    pub especialidad: bool,
}
const fn ev(nombre: &'static str, corto: &'static str, color: &'static str, texto: &'static str, especialidad: bool) -> TipoEvento {
    TipoEvento { nombre, corto, color, texto, especialidad }
}
pub const TIPOS_EVENTO: [TipoEvento; 8] = [
    ev("Entrenamiento 21", "Ent. 21", "#c026d3", "#fff", false),
    ev("Entrenamiento BU", "Ent. BU", "#7c3aed", "#fff", false),
    ev("Rol de PJ", "Rol PJ", "#c026d3", "#fff", false),
    ev("Mini rol", "Mini rol", "#facc15", "#1c1917", false),
    ev("Capacitación élite", "Cap. élite", "#38bdf8", "#0c1a26", true),
    ev("Try Blackout Unit", "Try BU", "#7c3aed", "#fff", false),
    ev("Reunión", "Reunión", "#ef4444", "#fff", false),
    ev("Misión", "Misión", "#facc15", "#1c1917", false),
];
pub const ESPECIALIDADES_CAP: [(&str, &str); 3] = [("asalto", "Asalto"), ("apoyo", "Apoyo"), ("recon", "Recon")];

pub fn tipo_evento(nombre: &str) -> Option<&'static TipoEvento> {
    TIPOS_EVENTO.iter().find(|t| t.nombre == nombre)
}
pub fn color_tipo(nombre: &str) -> &'static str {
    tipo_evento(nombre).map(|t| t.color).unwrap_or("#64748b")
}
pub fn texto_tipo(nombre: &str) -> &'static str {
    tipo_evento(nombre).map(|t| t.texto).unwrap_or("#fff")
}

/// Color de la etiqueta de cada tipo de actividad registrada (gris si no está).
pub fn color_tipo_act(id: &str) -> &'static str {
    match id {
        "ent_21" | "try_21" | "rol_pj" => "#c026d3",
        "cap_sombra" => "#64748b",
        "ent_bu" | "try_bu" => "#7c3aed",
        "ent_esp" | "try_esp" => "#38bdf8",
        "minirol" | "mision" | "mis_21" | "mis_bu" | "mis_elite" => "#facc15",
        _ => "#8a92a1",
    }
}

// ------------------------------------------------------------------ secciones del menú

#[derive(Clone, Copy, Debug)]
pub struct Seccion {
    pub id: &'static str,
    pub titulo: &'static str,
    pub icono: &'static str,
    pub grupo: &'static str,
    pub rango_minimo: i32,
    pub en_menu: bool,
    pub padre: Option<&'static str>,
}
const fn sec(id: &'static str, titulo: &'static str, icono: &'static str, grupo: &'static str, rango_minimo: i32) -> Seccion {
    Seccion { id, titulo, icono, grupo, rango_minimo, en_menu: true, padre: None }
}
const fn oculta(mut s: Seccion, padre: Option<&'static str>) -> Seccion {
    s.en_menu = false;
    s.padre = padre;
    s
}

pub const SECCIONES: [Seccion; 25] = [
    sec("inicio", "Inicio", "▦", "Principal", 2),
    oculta(sec("anuncios", "Anuncios", "✉", "Principal", 2), None),
    sec("perfil", "Mi perfil", "◉", "Principal", 2),
    sec("escalafon", "Escalafón", "≡", "Principal", 2),
    sec("calendario", "Calendario", "▤", "Principal", 2),
    sec("reglamento", "Reglamento", "§", "Principal", 2),
    sec("debrief", "Herramienta de Debrief", "✎", "Principal", 2),
    sec("actividad", "Registrar actividad", "✚", "Principal", 2),
    sec("inactividad", "Informar inactividad", "☾", "Principal", 2),
    sec("foro", "Reporte de bugs", "✎", "Principal", 2),
    sec("suboficiales", "Actividad de Sub-Oficiales", "◆", "Oficialidad", 4),
    sec("elites", "Actividad de Élites", "▲", "Oficialidad", 4),
    sec("bu", "Blackout Unit", "⬢", "Oficialidad", 4),
    sec("ascensos", "Herramienta de ascensos", "⇧", "Oficialidad", 4),
    sec("nombres", "Cambios de nombre", "✎", "Oficialidad", 4),
    sec("miembros", "Miembros de la legión", "☰", "Comandancia", 6),
    sec("anuncios_cmd", "Creador de anuncios", "✉", "Comandancia", 6),
    sec("inactividades", "Inactividades", "☾", "Comandancia", 6),
    sec("oficiales", "Actividad Oficiales y Comandantes", "★", "Comandancia", 6),
    sec("revision", "Revisión de actividad", "◎", "Comandancia", 6),
    sec("admin", "Panel de administrador", "⚙", "Comandancia", 7),
    oculta(sec("usuarios", "Panel de administrador · Usuarios y rangos", "⚙", "Comandancia", 7), Some("admin")),
    oculta(sec("logs", "Panel de administrador · Logs", "☷", "Comandancia", 7), Some("admin")),
    oculta(sec("herramientas", "Panel de administrador · Habilitación de herramientas", "⚙", "Comandancia", 7), Some("admin")),
    oculta(sec("enlaces", "Panel de administrador · Enlaces de Discord", "⚙", "Comandancia", RANGO_ADMIN), Some("admin")),
];

pub fn seccion(id: &str) -> Option<&'static Seccion> {
    SECCIONES.iter().find(|s| s.id == id)
}

/// Herramientas que el Panel de administrador puede bloquear.
pub const HERRAMIENTAS_BLOQUEABLES: [&str; 8] =
    ["calendario", "debrief", "actividad", "inactividad", "bu", "ascensos", "nombres", "anuncios_cmd"];
/// Puesta en marcha: herramientas remarcadas en verde. Vacío = sin aviso.
pub const SECCIONES_HABILITADAS: [&str; 0] = [];
pub const AVISO_HABILITADAS: &str = "De momento, solo utilizar las herramientas que están remarcadas de verde. Las marcadas en rojo no se deben usar por ahora.";
/// Secciones donde el Administrador Web puede usar el "Modo orden".
pub const SECCIONES_ORDENABLES: [&str; 6] = ["escalafon", "suboficiales", "elites", "bu", "miembros", "oficiales"];

/// Íconos SVG del menú (paths de 24×24).
pub fn icono_menu(id: &str) -> Option<&'static str> {
    Some(match id {
        "inicio" => r#"<path d="M3 10.5 12 3l9 7.5"/><path d="M5 9v11h5v-6h4v6h5V9"/>"#,
        "perfil" => r#"<circle cx="12" cy="8" r="4"/><path d="M4 21c1.4-4 4.4-6 8-6s6.6 2 8 6"/>"#,
        "escalafon" => r#"<path d="M12 3 4 7l8 4 8-4z"/><path d="m4 12 8 4 8-4M4 17l8 4 8-4"/>"#,
        "calendario" => r#"<rect x="3" y="5" width="18" height="16" rx="2.5"/><path d="M3 10h18M8 3v4M16 3v4"/>"#,
        "reglamento" => r#"<path d="M5 4.5A1.5 1.5 0 0 1 6.5 3H19v15H6.5A1.5 1.5 0 0 0 5 19.5z"/><path d="M5 19.5A1.5 1.5 0 0 0 6.5 21H19M9 7h6M9 11h6"/>"#,
        "debrief" => r#"<rect x="5" y="4" width="14" height="17" rx="2"/><path d="M9 4V3h6v1M9 10h6M9 14h6M9 18h3"/>"#,
        "actividad" => r#"<circle cx="12" cy="12" r="9"/><path d="M12 8v8M8 12h8"/>"#,
        "inactividad" => r#"<path d="M20 14.5A8.5 8.5 0 1 1 9.5 4 6.5 6.5 0 0 0 20 14.5z"/>"#,
        "anuncios_cmd" => r#"<path d="M4 10v4a1 1 0 0 0 1 1h2l6 4V5L7 9H5a1 1 0 0 0-1 1z"/><path d="M17 9a4 4 0 0 1 0 6M19.5 6.5a7.5 7.5 0 0 1 0 11"/>"#,
        "inactividades" => r#"<path d="M15.5 14A7 7 0 1 1 8 5.5a5.2 5.2 0 0 0 7.5 8.5z"/><path d="M17 5h4M18 9h3M14 19h7"/>"#,
        "foro" => r#"<rect x="8" y="7" width="8" height="13" rx="4"/><path d="M12 7V5M9.5 4.5 10.5 6M14.5 4.5 13.5 6M4 13h4M16 13h4M5 19l3-1.5M19 19l-3-1.5M5 8l3 2M19 8l-3 2"/>"#,
        "suboficiales" => r#"<path d="m5 9 7-4 7 4M5 14l7-4 7 4M5 19l7-4 7 4"/>"#,
        "elites" => r#"<path d="M12 3l8 3v6c0 4.6-3.4 8-8 9-4.6-1-8-4.4-8-9V6z"/><path d="m9 12 2 2 4-4"/>"#,
        "bu" => r#"<path d="M9 2.5C4.3 4.6 4 11.2 9.6 14.2"/><path d="M15 2.5c4.7 2.1 5 8.7-.6 11.7"/><path d="M12 4.5c-1.9 3.2-1.9 8.3 0 12.8 1.9-4.5 1.9-9.6 0-12.8z"/><path d="M10.2 18.6c-3.6.1-6.4-1.5-7.9-4.4M13.8 18.6c3.6.1 6.4-1.5 7.9-4.4"/><path d="M10.8 21.3c-3 .1-5.4-.8-7-2.5M13.2 21.3c3 .1 5.4-.8 7-2.5"/>"#,
        "ascensos" => r#"<path d="M12 20V5M5.5 11.5 12 5l6.5 6.5"/><path d="M5 20h14"/>"#,
        "nombres" => r#"<path d="M4 20h4L19 9l-4-4L4 16z"/><path d="m13 7 4 4M13 20h7"/>"#,
        "soldados" | "cabos" => r#"<circle cx="12" cy="12" r="3"/><circle cx="12" cy="12" r="8"/>"#,
        "miembros" => r#"<circle cx="9" cy="8" r="3.5"/><path d="M2.5 20c1-3.5 3.5-5 6.5-5s5.5 1.5 6.5 5"/><path d="M16 4.6a3.5 3.5 0 0 1 0 6.8M18 15.2c2 .6 3.2 2.2 3.7 4.8"/>"#,
        "oficiales" => r#"<path d="m12 3 2.7 5.6 6.1.8-4.5 4.3 1.1 6.1L12 16.9l-5.4 2.9 1.1-6.1-4.5-4.3 6.1-.8z"/>"#,
        "revision" => r#"<path d="M3 3v18h18"/><path d="m7 15 4-4 3 3 6-7"/>"#,
        "logs" => r#"<path d="M8 6h13M8 12h13M8 18h13"/><path d="M3.5 6h.01M3.5 12h.01M3.5 18h.01" stroke-width="3"/>"#,
        "admin" => r#"<path d="M12 3l7.5 3v5.5c0 4.4-3.1 8.3-7.5 9.5-4.4-1.2-7.5-5.1-7.5-9.5V6z"/><path d="M9 12l2 2 4-4"/>"#,
        "usuarios" => r#"<circle cx="12" cy="12" r="3"/><path d="M12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M5.3 18.7l2.1-2.1M16.6 7.4l2.1-2.1"/>"#,
        _ => return None,
    })
}

/// SVG completo de un ícono del menú (o el símbolo de respaldo escapado).
pub fn svg_icono(id: &str, simbolo: &str) -> String {
    match icono_menu(id) {
        Some(p) => format!(
            r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">{p}</svg>"#
        ),
        None => crate::util::esc(if simbolo.is_empty() { "•" } else { simbolo }),
    }
}

pub const CANDADO: &str = r#"<svg class="menu-candado" viewBox="0 0 24 24" aria-hidden="true"><rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/></svg>"#;
pub const ICONO_DISCORD: &str = r#"<svg class="ico-discord" viewBox="0 0 24 24" aria-hidden="true"><path fill="currentColor" d="M20.3 4.4A19.8 19.8 0 0 0 15.4 3l-.6 1.3a18.4 18.4 0 0 0-5.6 0L8.6 3a19.7 19.7 0 0 0-4.9 1.5C.6 9.1-.3 13.6.1 18.1a19.9 19.9 0 0 0 6 3l1.3-2.1a13 13 0 0 1-2-1l.5-.4a14.2 14.2 0 0 0 12.2 0l.5.4a13 13 0 0 1-2 1l1.3 2.1a19.8 19.8 0 0 0 6-3c.5-5.2-.8-9.7-3.6-13.7zM8 15.4c-1.2 0-2.2-1.1-2.2-2.4S6.8 10.6 8 10.6s2.2 1.1 2.2 2.4-1 2.4-2.2 2.4zm8 0c-1.2 0-2.2-1.1-2.2-2.4s1-2.4 2.2-2.4 2.2 1.1 2.2 2.4-1 2.4-2.2 2.4z"/></svg>"#;

// ------------------------------------------------------------------ retratos

/// Icónicos que usan otra versión del modelo.
pub const RETRATOS_ALIAS: [(&str, &str); 2] = [("pluto", "pluto_p2"), ("ridge", "ridge_p2")];
pub const RETRATOS_ICONICOS: [&str; 27] = [
    "niner", "trigger", "ki_adi_mundi", "yarael_poof", "mace_windu", "pluto_p2", "ridge_p2", "bacara", "blackout",
    "bullseye", "contrail", "epsilon", "etal", "finn", "griggs", "jet", "keller", "levet", "mark", "mustang",
    "racetrack", "rancor_hammer", "shade", "sixseed", "spark", "stance", "thruster",
];

/// Minutos durante los que el autor puede anular una actividad que cargó.
pub const MINUTOS_ANULAR: i64 = 10;
