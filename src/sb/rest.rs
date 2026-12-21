//! PostgREST: constructor de consultas al estilo de supabase-js.
//!
//! ```ignore
//! let filas: Vec<Miembro> = de("miembros").select("*").eq("activo", true).order("nombre", true).get().await?;
//! let n: serde_json::Value = rpc("registrar_actividad", json!({ "p_tipo": "ent_21", ... })).await?;
//! ```

use serde::de::DeserializeOwned;
use serde::Serialize;

use super::{encode, headers_supabase, http, url_base, Cuerpo, Error};

/// Tope de filas por respuesta de Supabase (db-max-rows).
pub const PAGINA: usize = 1000;

#[derive(Clone, Debug)]
pub struct Q {
    tabla: String,
    params: Vec<(String, String)>,
    orden: Vec<String>,
    limite: Option<usize>,
    desde: Option<usize>,
}

pub fn de(tabla: &str) -> Q {
    Q { tabla: tabla.to_string(), params: vec![], orden: vec![], limite: None, desde: None }
}

/// Valor para filtros `in.(…)` / `cs.{…}`: se entrecomilla si hace falta.
fn lit(v: &str) -> String {
    if v.chars().any(|c| matches!(c, ',' | '(' | ')' | '"' | '{' | '}' | ' ' | '.' | ':')) {
        format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        v.to_string()
    }
}

impl Q {
    pub fn select(mut self, cols: &str) -> Self {
        self.params.retain(|(k, _)| k != "select");
        self.params.push(("select".into(), cols.replace(' ', "")));
        self
    }
    /// Filtro crudo de PostgREST: `filtro("fecha", "gte.2026-01-01")`.
    pub fn filtro(mut self, col: &str, op_valor: impl Into<String>) -> Self {
        self.params.push((col.to_string(), op_valor.into()));
        self
    }
    pub fn eq(self, col: &str, v: impl ToString) -> Self {
        let v = v.to_string();
        self.filtro(col, format!("eq.{v}"))
    }
    pub fn neq(self, col: &str, v: impl ToString) -> Self {
        let v = v.to_string();
        self.filtro(col, format!("neq.{v}"))
    }
    pub fn gt(self, col: &str, v: impl ToString) -> Self {
        let v = v.to_string();
        self.filtro(col, format!("gt.{v}"))
    }
    pub fn gte(self, col: &str, v: impl ToString) -> Self {
        let v = v.to_string();
        self.filtro(col, format!("gte.{v}"))
    }
    pub fn lt(self, col: &str, v: impl ToString) -> Self {
        let v = v.to_string();
        self.filtro(col, format!("lt.{v}"))
    }
    pub fn lte(self, col: &str, v: impl ToString) -> Self {
        let v = v.to_string();
        self.filtro(col, format!("lte.{v}"))
    }
    pub fn ilike(self, col: &str, patron: &str) -> Self {
        self.filtro(col, format!("ilike.{patron}"))
    }
    pub fn es_null(self, col: &str) -> Self {
        self.filtro(col, "is.null")
    }
    pub fn no_null(self, col: &str) -> Self {
        self.filtro(col, "not.is.null")
    }
    pub fn en<T: ToString>(self, col: &str, vals: &[T]) -> Self {
        let l: Vec<String> = vals.iter().map(|v| lit(&v.to_string())).collect();
        self.filtro(col, format!("in.({})", l.join(",")))
    }
    /// Columna array que contiene todos los valores (`@>`).
    pub fn contiene<T: ToString>(self, col: &str, vals: &[T]) -> Self {
        let l: Vec<String> = vals.iter().map(|v| lit(&v.to_string())).collect();
        self.filtro(col, format!("cs.{{{}}}", l.join(",")))
    }
    /// `or=(a.eq.1,b.is.null)`; `expr` sin paréntesis externos.
    pub fn or(mut self, expr: &str) -> Self {
        self.params.push(("or".into(), format!("({expr})")));
        self
    }
    pub fn order(mut self, col: &str, ascendente: bool) -> Self {
        self.orden.push(format!("{col}.{}", if ascendente { "asc" } else { "desc" }));
        self
    }
    pub fn limit(mut self, n: usize) -> Self {
        self.limite = Some(n);
        self
    }
    pub fn offset(mut self, n: usize) -> Self {
        self.desde = Some(n);
        self
    }

    fn url(&self) -> String {
        let mut ps: Vec<String> = self.params.iter().map(|(k, v)| format!("{}={}", encode(k), encode(v))).collect();
        if !self.orden.is_empty() {
            ps.push(format!("order={}", encode(&self.orden.join(","))));
        }
        if let Some(l) = self.limite {
            ps.push(format!("limit={l}"));
        }
        if let Some(o) = self.desde {
            ps.push(format!("offset={o}"));
        }
        let q = if ps.is_empty() { String::new() } else { format!("?{}", ps.join("&")) };
        format!("{}/rest/v1/{}{}", url_base(), self.tabla, q)
    }

    async fn enviar(&self, metodo: &str, prefer: &[&str], cuerpo: Option<String>) -> Result<String, Error> {
        let mut h = headers_supabase().await;
        h.push(("Content-Type", "application/json".into()));
        h.push(("Accept", "application/json".into()));
        if !prefer.is_empty() {
            h.push(("Prefer", prefer.join(",")));
        }
        let r = http(metodo, &self.url(), &h, cuerpo.map(Cuerpo::Texto)).await?.ok()?;
        Ok(r.texto)
    }

    /// SELECT (una página: lo que devuelva el servidor, hasta `limit` o 1000).
    pub async fn get<T: DeserializeOwned>(self) -> Result<Vec<T>, Error> {
        let t = self.enviar("GET", &[], None).await?;
        parsear(&t)
    }

    /// SELECT de TODAS las filas, paginando de a 1000 (el original perdía filas sin avisar).
    /// Conviene que la consulta tenga un `order` estable.
    pub async fn todos<T: DeserializeOwned>(self) -> Result<Vec<T>, Error> {
        let tope = self.limite;
        let mut todo: Vec<T> = Vec::new();
        let mut desde = self.desde.unwrap_or(0);
        loop {
            let mut q = self.clone();
            let falta = tope.map(|t| t.saturating_sub(todo.len())).unwrap_or(PAGINA);
            if falta == 0 {
                return Ok(todo);
            }
            q.limite = Some(falta.min(PAGINA));
            q.desde = Some(desde);
            let lote: Vec<T> = q.get().await?;
            let n = lote.len();
            todo.extend(lote);
            if n < falta.min(PAGINA) {
                return Ok(todo);
            }
            desde += n;
        }
    }

    /// SELECT de 0 o 1 fila.
    pub async fn uno<T: DeserializeOwned>(self) -> Result<Option<T>, Error> {
        let mut v: Vec<T> = self.limit(1).get().await?;
        Ok(v.pop())
    }

    /// Cantidad de filas que cumplen los filtros (sin traerlas).
    pub async fn contar(self) -> Result<usize, Error> {
        let mut h = headers_supabase().await;
        h.push(("Prefer", "count=exact".into()));
        let q = self.limit(0);
        let r = http("GET", &q.url(), &h, None).await?.ok()?;
        Ok(r.header("content-range").and_then(|c| c.rsplit('/').next().and_then(|n| n.parse().ok())).unwrap_or(0))
    }

    pub async fn insert<T: DeserializeOwned, B: Serialize + ?Sized>(self, cuerpo: &B) -> Result<Vec<T>, Error> {
        let b = serde_json::to_string(cuerpo).map_err(|e| Error::nuevo(e.to_string()))?;
        let t = self.enviar("POST", &["return=representation"], Some(b)).await?;
        parsear(&t)
    }

    pub async fn insert_sin<B: Serialize + ?Sized>(self, cuerpo: &B) -> Result<(), Error> {
        let b = serde_json::to_string(cuerpo).map_err(|e| Error::nuevo(e.to_string()))?;
        self.enviar("POST", &["return=minimal"], Some(b)).await.map(|_| ())
    }

    /// INSERT … ON CONFLICT (`en_conflicto` = columnas separadas por coma) DO UPDATE.
    pub async fn upsert<T: DeserializeOwned, B: Serialize + ?Sized>(mut self, cuerpo: &B, en_conflicto: &str) -> Result<Vec<T>, Error> {
        self.params.push(("on_conflict".into(), en_conflicto.into()));
        let b = serde_json::to_string(cuerpo).map_err(|e| Error::nuevo(e.to_string()))?;
        let t = self.enviar("POST", &["return=representation", "resolution=merge-duplicates"], Some(b)).await?;
        parsear(&t)
    }

    pub async fn update<T: DeserializeOwned, B: Serialize + ?Sized>(self, cuerpo: &B) -> Result<Vec<T>, Error> {
        let b = serde_json::to_string(cuerpo).map_err(|e| Error::nuevo(e.to_string()))?;
        let t = self.enviar("PATCH", &["return=representation"], Some(b)).await?;
        parsear(&t)
    }

    pub async fn update_sin<B: Serialize + ?Sized>(self, cuerpo: &B) -> Result<(), Error> {
        let b = serde_json::to_string(cuerpo).map_err(|e| Error::nuevo(e.to_string()))?;
        self.enviar("PATCH", &["return=minimal"], Some(b)).await.map(|_| ())
    }

    pub async fn delete(self) -> Result<(), Error> {
        self.enviar("DELETE", &["return=minimal"], None).await.map(|_| ())
    }
}

fn parsear<T: DeserializeOwned>(t: &str) -> Result<T, Error> {
    let t = if t.trim().is_empty() { "null" } else { t };
    serde_json::from_str(t).map_err(|e| Error::nuevo(format!("Respuesta inesperada del servidor: {e}")))
}

/// Llama una función SQL (RPC). `args` = objeto JSON con los parámetros `p_…`.
pub async fn rpc<T: DeserializeOwned>(nombre: &str, args: serde_json::Value) -> Result<T, Error> {
    let mut h = headers_supabase().await;
    h.push(("Content-Type", "application/json".into()));
    h.push(("Accept", "application/json".into()));
    let url = format!("{}/rest/v1/rpc/{}", url_base(), nombre);
    let r = http("POST", &url, &h, Some(Cuerpo::Texto(args.to_string()))).await?.ok()?;
    parsear(&r.texto)
}

/// RPC sin resultado útil.
pub async fn rpc_sin(nombre: &str, args: serde_json::Value) -> Result<(), Error> {
    rpc::<serde_json::Value>(nombre, args).await.map(|_| ())
}
