//! Piezas compartidas de la Herramienta de ascensos: datos, tabla del recuento, resumen y modal de informes.

use std::collections::HashMap;
use std::sync::Arc;

use leptos::prelude::*;
use serde::Deserialize;
use serde_json::Value;

use super::lector::{
    actividad_informe, fecha_de_link, fecha_informe, lugar_fecha, nombre_actividad, norm_nombre, texto_grupos, tipo, tipos_usados, InformeAsc, PersonaAsc,
};
use crate::modelos::Miembro;
use crate::util::{plural, url_segura};
use crate::vistas::miembros::abrir;

/// Fila de `ascensos_revisiones`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Revision {
    pub id: i64,
    pub titulo: String,
    pub revision: String,
    pub informes: Vec<Value>,
    pub resultado: Vec<Value>,
    pub estado: String,
    pub creado_por: Option<String>,
    pub creado_en: String,
    pub actualizado_por: Option<String>,
    pub actualizado_en: String,
    pub verificado_por: Option<String>,
    pub verificado_en: Option<String>,
    pub efectos_bu: Option<Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PerfilCorto {
    pub id: String,
    pub nombre: String,
    pub miembro_id: Option<i64>,
}

/// Solo lo necesario de `perfiles` (el original traía todo, con Steam, Discord y estado).
pub async fn perfiles_cortos() -> Vec<PerfilCorto> {
    crate::sb::rest::de("perfiles_publicos").select("id,nombre,miembro_id").order("creado_en", true).todos().await.unwrap_or_default()
}

/// Personas y perfiles, para nombres de autores y links a perfiles.
#[derive(Clone, Default)]
pub struct Datos {
    pub personas: Arc<Vec<Miembro>>,
    perfiles: Arc<HashMap<String, PerfilCorto>>,
    por_id: Arc<HashMap<i64, usize>>,
    /// Nombre normalizado → id (para el link al perfil).
    pub por_nombre: Arc<HashMap<String, i64>>,
}

impl Datos {
    pub fn nuevo(personas: Vec<Miembro>, perfiles: Vec<PerfilCorto>) -> Datos {
        let por_id = personas.iter().enumerate().map(|(i, p)| (p.id, i)).collect();
        let por_nombre = personas.iter().map(|m| (norm_nombre(&m.nombre), m.id)).collect();
        Datos {
            personas: Arc::new(personas),
            perfiles: Arc::new(perfiles.into_iter().map(|p| (p.id.clone(), p)).collect()),
            por_id: Arc::new(por_id),
            por_nombre: Arc::new(por_nombre),
        }
    }
    pub fn persona(&self, id: i64) -> Option<&Miembro> {
        self.por_id.get(&id).map(|i| &self.personas[*i])
    }
    /// "GRADO Nombre" del miembro de la cuenta, o el nombre de la cuenta, o "—".
    pub fn autor(&self, uid: &Option<String>) -> String {
        let Some(p) = uid.as_ref().and_then(|u| self.perfiles.get(u)) else { return "—".into() };
        match p.miembro_id.and_then(|m| self.persona(m)) {
            Some(m) => format!("{} {}", m.grado(), m.nombre),
            None => p.nombre.clone(),
        }
    }
}

/// `21/12/26, 14:05` (como `toLocaleString('es-AR', {dateStyle:'short', timeStyle:'short'})`), en hora de España.
pub fn fecha_hora(ts: &str) -> String {
    crate::util::ts_es(ts).map(|d| d.format("%d/%m/%y, %H:%M").to_string()).unwrap_or_default()
}

// ------------------------------------------------------------------ orden de la tabla

#[derive(Clone, Debug, PartialEq)]
pub struct OrdenAsc {
    pub id: String,
    pub dir: i32,
}

impl Default for OrdenAsc {
    fn default() -> Self {
        OrdenAsc { id: "actividades".into(), dir: -1 }
    }
}

pub fn siguiente_orden(o: &OrdenAsc, id: &str) -> OrdenAsc {
    if o.id != id {
        OrdenAsc { id: id.into(), dir: if id == "nombre" || id == "grado" { 1 } else { -1 } }
    } else {
        OrdenAsc { id: id.into(), dir: -o.dir }
    }
}

pub fn ordenar_personas(lista: &mut [PersonaAsc], o: &OrdenAsc) {
    let rangos: Vec<String> = crate::config::RANGOS_LEGION.iter().map(|r| crate::util::norm_rango(r)).collect();
    let val = |p: &PersonaAsc| -> (i64, String) {
        match o.id.as_str() {
            "nombre" => (0, norm_nombre(&p.nombre)),
            "grado" => (rangos.iter().position(|r| *r == crate::util::norm_rango(&p.grado)).map(|i| i as i64).unwrap_or(-1), String::new()),
            "actividades" => (p.actividades, String::new()),
            "lider" => (p.lider, String::new()),
            "sub" => (p.sub, String::new()),
            t if t.starts_with("t_") => (p.por(&t[2..]), String::new()),
            _ => (0, String::new()),
        }
    };
    lista.sort_by(|a, b| {
        let (x, y) = (val(a), val(b));
        let c = x.cmp(&y);
        let c = if o.dir < 0 { c.reverse() } else { c };
        c.then_with(|| norm_nombre(&a.nombre).cmp(&norm_nombre(&b.nombre)))
    });
}

/// Encabezado ordenable.
pub fn th_orden(orden: RwSignal<OrdenAsc>, id: String, texto: String, clase: &'static str, ancho: bool) -> impl IntoView {
    let id2 = id.clone();
    let id3 = id.clone();
    let id4 = id.clone();
    view! {
        <th class=move || format!("{clase} {}", if orden.with(|o| o.id == id2) { "ordenada" } else { "" })
            data-orden=id4 data-ancho-min=ancho.then_some("150") data-sin-cortar=ancho.then_some("")
            on:click=move |_| orden.update(|o| *o = siguiente_orden(o, &id3))>
            {texto}{move || orden.with(|o| if o.id == id { if o.dir > 0 { " ▲" } else { " ▼" } } else { "" })}
        </th>
    }
}

// ------------------------------------------------------------------ resumen y tabla

pub fn resumen(lista: &[PersonaAsc], n_informes: usize) -> impl IntoView {
    let tot = |f: fn(&PersonaAsc) -> i64| lista.iter().map(f).sum::<i64>();
    let t = |n: i64, txt: &'static str| view! { <div class="tarjeta resumen-vista"><div class="dato-grande">{n}</div><div class="dato-etiqueta">{txt}</div></div> };
    view! {
        <div class="rejilla resumen-hoja">
            {t(n_informes as i64, "Informes")}{t(lista.len() as i64, "Personas")}
            {t(tot(|p| p.actividades), "Actividades")}{t(tot(|p| p.lider), "Liderazgos")}{t(tot(|p| p.sub), "Subliderazgos")}
        </div>
    }
}

/// Botón "N informes ▾" de una fila.
pub fn celda_informes(p: &PersonaAsc, abierto: RwSignal<bool>) -> AnyView {
    if p.informes.is_empty() {
        return view! { <span class="tenue">"—"</span> }.into_any();
    }
    let t = plural(p.informes.len() as i64, "informe", "informes");
    view! {
        <button type="button" class="asc-ver-en" aria-expanded=move || abierto.get().to_string() on:click=move |_| abierto.update(|a| *a = !*a)>
            {t}" "<i>"▾"</i>
        </button>
    }
    .into_any()
}

/// Fila que se despliega con los informes donde figura la persona (actividad, link y fecha de cada uno).
pub fn fila_informes(p: &PersonaAsc, informes: &[InformeAsc], columnas: usize, abierto: RwSignal<bool>) -> Option<AnyView> {
    if p.informes.is_empty() {
        return None;
    }
    let mut ids = p.informes.clone();
    ids.sort();
    let items = ids
        .into_iter()
        .filter_map(|i| {
            let inf = informes.get(i)?;
            let (lugar, f_tit) = lugar_fecha(&inf.titulo, crate::util::hoy());
            let sin_fecha = f_tit.is_none() && fecha_de_link(&inf.link).is_none();
            let fecha = if sin_fecha { "Sin fecha".to_string() } else { crate::util::fecha_corta(fecha_informe(inf, None)) };
            let nombre = {
                let n = nombre_actividad(&actividad_informe(inf));
                if !n.is_empty() { n.to_string() } else if !inf.titulo.is_empty() { inf.titulo.clone() } else { format!("Informe {}", i + 1) }
            };
            let link = inf.link.clone();
            Some(view! {
                <li><strong>{nombre}</strong>" "
                    {if url_segura(&link) {
                        view! { <a href=link.clone() target="_blank" rel="noopener noreferrer">{link.clone()}</a> }.into_any()
                    } else {
                        view! { <span class="tenue">"Sin link"</span> }.into_any()
                    }}" "
                    <span class="tenue">{fecha}{(!lugar.is_empty()).then(|| format!(" · {lugar}"))}</span></li>
            })
        })
        .collect_view();
    Some(view! { <tr class="asc-en" hidden=move || !abierto.get()><td colspan=columnas><ul>{items}</ul></td></tr> }.into_any())
}

/// Tabla de solo lectura del recuento (ordenable, con los informes de cada uno desplegables).
pub fn tabla_ascenso(lista: Vec<PersonaAsc>, informes: Arc<Vec<InformeAsc>>, orden: RwSignal<OrdenAsc>, datos: Datos) -> impl IntoView {
    let tipos = tipos_usados(&lista);
    let cols = 6 + tipos.len();
    let cuerpo = move || {
        let mut l = lista.clone();
        orden.with(|o| ordenar_personas(&mut l, o));
        if l.is_empty() {
            return vec![view! { <tr><td colspan=cols class="vacio-chico">"Ninguna tropa entra en esta revisión."</td></tr> }.into_any()];
        }
        let tipos = tipos_usados(&l);
        let mut out = vec![];
        for p in l {
            let abierto = RwSignal::new(false);
            let n = |v: i64| view! { <td class=if v != 0 { "num" } else { "num cero" }>{if v != 0 { v.to_string() } else { "–".into() }}</td> };
            let nombre = match datos.por_nombre.get(&norm_nombre(&p.nombre)) {
                Some(id) => view! { <a class="link-perfil" href=format!("#/perfil?id={id}")>{p.nombre.clone()}</a> }.into_any(),
                None => view! { {p.nombre.clone()} }.into_any(),
            };
            out.push(
                view! {
                    <tr>
                        <td class="tenue">{p.grado.clone()}</td>
                        <td class="v-nombre">{nombre}</td>
                        {tipos.iter().map(|t| n(p.por(t))).collect_view()}
                        <td class="num"><b>{p.actividades}</b></td>{n(p.lider)}{n(p.sub)}
                        <td>{celda_informes(&p, abierto)}</td>
                    </tr>
                }
                .into_any(),
            );
            if let Some(f) = fila_informes(&p, &informes, cols, abierto) {
                out.push(f);
            }
        }
        out
    };
    view! {
        <table class="datos tabla-vista"><thead><tr>
            {th_orden(orden, "grado".into(), "Rango".into(), "", false)}{th_orden(orden, "nombre".into(), "Nombre".into(), "", true)}
            {tipos.iter().map(|t| th_orden(orden, format!("t_{t}"), tipo(t).map(|x| x.2).unwrap_or("").into(), "num", false)).collect_view()}
            {th_orden(orden, "actividades".into(), "Total actividades".into(), "num", false)}
            {th_orden(orden, "lider".into(), "Liderazgos".into(), "num", false)}
            {th_orden(orden, "sub".into(), "Subliderazgos".into(), "num", false)}
            <th>"En los informes"</th>
        </tr></thead><tbody>{cuerpo}</tbody></table>
    }
}

/// Modal con el texto original de los informes.
pub fn ver_informes(informes: Vec<InformeAsc>) {
    let titulo = if informes.len() == 1 {
        if informes[0].titulo.is_empty() { "Informe".to_string() } else { informes[0].titulo.clone() }
    } else {
        format!("Informes ({})", informes.len())
    };
    abrir(titulo, "", move |modal| {
        let varios = informes.len() > 1;
        let lista = informes
            .iter()
            .map(|inf| {
                let act = {
                    let n = nombre_actividad(&actividad_informe(inf));
                    if !n.is_empty() { n.to_string() } else { tipo(&inf.tipo).map(|t| t.1.to_string()).unwrap_or_default() }
                };
                let meta = !inf.tipo.is_empty() || !inf.cuenta.is_empty() || !inf.link.is_empty();
                let link = inf.link.clone();
                view! {
                    {varios.then(|| view! { <h4 style="margin:12px 0 6px">{if inf.titulo.is_empty() { "Informe".to_string() } else { inf.titulo.clone() }}</h4> })}
                    {meta.then(|| view! {
                        <p class="tenue" style="margin:0 0 6px;font-size:13px">
                            {act}
                            {(!inf.cuenta.is_empty()).then(|| format!(" · cuenta {}", texto_grupos(&inf.cuenta)))}
                            {url_segura(&link).then(|| view! { " · "<a href=link.clone() target="_blank" rel="noopener noreferrer">"Abrir en Discord ↗"</a> })}
                        </p>
                    })}
                    <pre class="asc-pre">{inf.texto.clone()}</pre>
                }
            })
            .collect_view();
        let m = modal.clone();
        view! {
            {lista}
            <div class="modal-pie"><button class="btn primario" on:click=move |_| m.cerrar()>"Cerrar"</button></div>
        }
        .into_any()
    });
}
