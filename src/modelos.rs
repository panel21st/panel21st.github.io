//! Estructuras de las tablas que comparten varios módulos. Todas toleran columnas faltantes (`serde(default)`).
//! Los módulos pueden definir sus propias estructuras para tablas que solo usan ellos.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Perfil {
    pub id: String,
    pub nombre: String,
    pub rango: i32,
    pub rango_manual: bool,
    /// datos | pendiente | aprobada | rechazada
    pub estado: String,
    pub miembro_id: Option<i64>,
    pub creado_en: String,
    pub discord_id: Option<String>,
    pub discord_usuario: Option<String>,
    pub discord_nombre: Option<String>,
    pub discord_avatar: Option<String>,
    pub discord_vinculado_en: Option<String>,
    pub decl_grado: Option<String>,
    pub decl_clon: Option<String>,
    pub decl_jedi: Option<String>,
    pub decl_steam: Option<String>,
    pub decl_discord: Option<String>,
    pub suspendida: bool,
    pub suspendida_en: Option<String>,
    pub suspendida_por: Option<String>,
    pub aprobado_por: Option<String>,
    pub aprobado_en: Option<String>,
    pub notif_vistas_en: Option<String>,
}

impl Perfil {
    /// Suspendida de verdad (al Administrador Web nunca se lo suspende).
    pub fn de_baja(&self) -> bool {
        self.suspendida && self.rango < 8
    }
    pub fn sin_discord(&self) -> bool {
        self.discord_id.as_deref().unwrap_or("").is_empty()
    }
    pub fn aprobada(&self) -> bool {
        self.estado == "aprobada" && !self.de_baja()
    }
    /// Nombre a mostrar: el de Discord si hay, si no el de la cuenta.
    pub fn nombre_visible(&self) -> String {
        self.discord_nombre.clone().filter(|s| !s.is_empty()).or_else(|| self.discord_usuario.clone().filter(|s| !s.is_empty())).unwrap_or_else(|| self.nombre.clone())
    }
    /// Avatar de Discord solo si es del CDN oficial.
    pub fn avatar_seguro(&self) -> Option<String> {
        self.discord_avatar.clone().filter(|u| {
            u.starts_with("https://cdn.discordapp.com/") && !u.chars().any(|c| c.is_whitespace() || matches!(c, '\'' | '"' | '<' | '>'))
        })
    }
}

/// Miembro de la legión (tabla `miembros`) o tropa (tabla `tropas`, con `tropa = true`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Miembro {
    pub id: i64,
    pub nombre: String,
    pub categoria: String,
    pub grado: Option<String>,
    pub numero_clon: Option<String>,
    pub nombre_jedi: Option<String>,
    pub nombre_iconico: Option<String>,
    pub steam_id: Option<String>,
    pub steam_id64: Option<String>,
    pub discord_id: Option<String>,
    pub elite: Option<String>,
    pub fecha_rango: Option<String>,
    pub fecha_ingreso: Option<String>,
    pub notas: Option<String>,
    pub activo: bool,
    pub creado_en: String,
    pub orden: Option<i64>,
    pub modelo: Option<String>,
    pub nombres_anteriores: Vec<String>,
    pub baja_desde: Option<String>,
    pub baja_en: Option<String>,
    pub rango_staff: Option<String>,
    /// No es columna: lo marca el cliente para las filas de `tropas`.
    #[serde(skip_serializing)]
    pub tropa: bool,
}

impl Miembro {
    pub fn grado(&self) -> &str {
        self.grado.as_deref().unwrap_or("")
    }
    pub fn elite(&self) -> &str {
        self.elite.as_deref().unwrap_or("")
    }
    /// "GRADO Nombre"
    pub fn nombre_completo(&self) -> String {
        format!("{} {}", self.grado(), self.nombre).trim().to_string()
    }
    pub fn tiene_iconico(&self) -> bool {
        self.nombre_iconico.as_deref().map(|n| !n.trim().is_empty() && n.trim().to_lowercase() != "no").unwrap_or(false)
    }
    pub fn es_elite(&self) -> bool {
        crate::config::es_elite(self.elite())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EfectoTipo {
    pub tipo: String,
    pub registro: String,
    pub columna: String,
    pub rol: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TipoActividad {
    pub id: String,
    pub nombre: String,
    pub orden: i32,
    pub activo: bool,
    /// No es columna: se completa con `tipos_actividad_efectos`.
    #[serde(skip_serializing)]
    pub efectos: Vec<EfectoTipo>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Actividad {
    pub id: i64,
    pub tipo: String,
    pub fecha: String,
    pub hora: String,
    pub link: String,
    pub notas: String,
    pub autor_perfil: Option<String>,
    pub autor_miembro: Option<i64>,
    pub participantes: Vec<i64>,
    pub ayudantes: Vec<i64>,
    pub efectos: serde_json::Value,
    pub anulada: bool,
    pub anulada_por: Option<String>,
    pub anulada_en: Option<String>,
    pub creado_en: String,
    pub especializacion: Option<String>,
    pub rechazada: bool,
    pub rechazo_motivo: Option<String>,
    pub resultados: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Evento {
    pub id: i64,
    pub fecha: String,
    pub hora: Option<String>,
    pub hora_fin: Option<String>,
    pub titulo: String,
    pub tipo: Option<String>,
    pub descripcion: Option<String>,
    pub creado_por: Option<String>,
    pub creado_en: String,
    pub organizadores: Vec<i64>,
    pub especialidad: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Anuncio {
    pub id: i64,
    pub titulo: String,
    pub bajada: String,
    pub cuerpo: String,
    pub etiqueta: String,
    pub foto: Option<String>,
    pub fondo: String,
    pub autor_perfil: Option<String>,
    pub autor_miembro: Option<i64>,
    pub autor_nombre: String,
    pub creado_en: String,
    pub editado_en: Option<String>,
}

/// Celda de una planilla (`registros`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Registro {
    pub id: i64,
    pub categoria: String,
    pub anio: i32,
    pub mes: u32,
    pub periodo: String,
    pub miembro_id: i64,
    pub columna: String,
    pub valor: Option<String>,
    pub bloqueado: bool,
    pub actualizado_por: Option<String>,
    pub actualizado_en: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistorialRango {
    pub miembro_id: i64,
    pub desde: String,
    pub grado: String,
    pub categoria: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Inactividad {
    pub id: i64,
    pub miembro_id: i64,
    pub autor_perfil: Option<String>,
    pub tipo: String,
    pub motivo: String,
    pub link: String,
    pub desde: String,
    pub hasta: String,
    pub creado_en: String,
    pub cancelada: bool,
    pub cancelada_en: Option<String>,
    pub anulada: bool,
    pub anulada_por: Option<String>,
    pub anulada_en: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Log {
    pub id: i64,
    pub creado_en: String,
    pub perfil: Option<String>,
    pub quien: String,
    pub seccion: String,
    pub accion: String,
    pub detalle: String,
}

// ------------------------------------------------------------------ orden de miembros (compartido)

use std::cmp::Ordering;

/// Por rango (mayor primero; los rangos desconocidos al final), después por `orden` manual y por nombre.
pub fn comparar_rango(a: &Miembro, b: &Miembro) -> Ordering {
    let (ia, ib) = (crate::util::indice_rango(a.grado()), crate::util::indice_rango(b.grado()));
    if ia != ib {
        return match (ia, ib) {
            (None, _) => Ordering::Greater,
            (_, None) => Ordering::Less,
            (Some(x), Some(y)) => {
                if crate::config::RANGO_MAYOR_PRIMERO {
                    y.cmp(&x)
                } else {
                    x.cmp(&y)
                }
            }
        };
    }
    let (oa, ob) = (a.orden.unwrap_or(i64::MAX), b.orden.unwrap_or(i64::MAX));
    oa.cmp(&ob).then_with(|| comparar_nombres(&a.nombre, &b.nombre))
}

/// Comparación de nombres insensible a mayúsculas y acentos (como `localeCompare`).
pub fn comparar_nombres(a: &str, b: &str) -> Ordering {
    crate::util::para_buscar(a).cmp(&crate::util::para_buscar(b)).then_with(|| a.cmp(b))
}

/// Por categoría (orden de `CATEGORIAS_MIEMBRO`) y después por rango.
pub fn ordenar_miembros(lista: &mut [Miembro]) {
    lista.sort_by(|a, b| {
        crate::config::indice_categoria(&a.categoria).cmp(&crate::config::indice_categoria(&b.categoria)).then_with(|| comparar_rango(a, b))
    });
}

/// Rango y categoría del miembro en una fecha: un cambio de rango rige desde el mes siguiente (`historial_rangos`).
pub fn miembro_en_fecha(m: &Miembro, historial: &[HistorialRango], fecha_iso: &str) -> Miembro {
    let h = historial
        .iter()
        .filter(|x| x.miembro_id == m.id && x.desde.as_str() <= fecha_iso)
        .max_by(|a, b| a.desde.cmp(&b.desde));
    match h {
        Some(h) if h.categoria != m.categoria || Some(&h.grado) != m.grado.as_ref() => {
            let mut x = m.clone();
            x.categoria = h.categoria.clone();
            if !h.grado.is_empty() {
                x.grado = Some(h.grado.clone());
            }
            x
        }
        _ => m.clone(),
    }
}
