//! Herramienta de ascensos → Actividad BU.
//! Al verificar una revisión, cada Registro de Misión suma +1 en "Misiones" y cada Registro de Entrenamiento BU suma +1 en
//! "Ent. BU participante" a los participantes que están en la BU ese mes (de soldado a mariscal). En un Entrenamiento BU,
//! el nombre que no coincide queda como petición en Actividad BU.

use std::collections::{HashMap, HashSet};

use chrono::{Datelike, NaiveDate};
use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::lector::{actividad, actividad_informe, distancia, fecha_informe, plano, InformeAsc, Leido, Linea, PersonaAsc};
use crate::modelos::{comparar_rango, Miembro};
use crate::sb::rest::{de, rpc};
use crate::sb::Error;
use crate::util::{norm_rango, plural};

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FilaPlantel {
    pub miembro_id: i64,
    pub anio: i32,
    pub mes: u32,
}

/// Todas las filas de plantel de la BU (paginando: el original se cortaba en 1000 filas).
pub async fn plantel_bu() -> Result<Vec<FilaPlantel>, Error> {
    de("registros")
        .select("miembro_id,anio,mes")
        .eq("categoria", "bu")
        .eq("columna", "_plantel")
        .no_null("valor")
        .order("anio", false)
        .order("mes", false)
        .order("miembro_id", true)
        .todos()
        .await
}

/// Quién figura en la BU en un mes: su planilla o, si no tiene, la última anterior (igual que `en_plantel_bu` de la base).
pub fn ids_bu_del_mes(plantel: &[FilaPlantel], anio: i32, mes: u32) -> HashSet<i64> {
    let k = anio * 100 + mes as i32;
    let ult = plantel.iter().map(|r| r.anio * 100 + r.mes as i32).filter(|x| *x <= k).max().unwrap_or(0);
    plantel.iter().filter(|r| r.anio * 100 + r.mes as i32 == ult).map(|r| r.miembro_id).collect()
}

/// Personas preparadas para buscar por nombre.
pub struct Indice {
    pub personas: Vec<Miembro>,
    planos: Vec<(String, String, String)>,
    anteriores: Vec<Vec<String>>,
}

impl Indice {
    pub fn nuevo(personas: Vec<Miembro>) -> Indice {
        let planos = personas
            .iter()
            .map(|p| (plano(&p.nombre), plano(p.nombre_iconico.as_deref().unwrap_or("")), plano(p.nombre_jedi.as_deref().unwrap_or(""))))
            .collect();
        let anteriores = personas.iter().map(|p| p.nombres_anteriores.iter().map(|x| plano(x)).collect()).collect();
        Indice { personas, planos, anteriores }
    }
    pub fn por_id(&self, id: i64) -> Option<&Miembro> {
        self.personas.iter().find(|p| p.id == id)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ident {
    pub id: Option<i64>,
    pub candidatos: Vec<i64>,
    /// Coincide con varios de la BU.
    pub repetido: bool,
    /// Coincide con un nombre anterior de alguien de la BU.
    pub anterior: bool,
}

/// `id` si coincide con un miembro de la BU · si no, `candidatos` con los posibles.
pub fn identificar(l: &Linea, ix: &Indice, ids: &HashSet<i64>) -> Ident {
    let n = plano(&l.nombre);
    let alias = plano(&l.alias);
    if n.is_empty() {
        return Ident::default();
    }
    let todos: Vec<usize> = (0..ix.personas.len()).collect();
    let mut exactos: Vec<usize> = todos.iter().copied().filter(|&i| ix.planos[i].0 == n).collect();
    if exactos.is_empty() {
        exactos = todos.iter().copied().filter(|&i| ix.planos[i].1 == n || ix.planos[i].2 == n).collect();
    }
    if exactos.len() > 1 && !alias.is_empty() {
        let con: Vec<usize> = exactos.iter().copied().filter(|&i| ix.planos[i].1 == alias || ix.planos[i].2 == alias).collect();
        if !con.is_empty() {
            exactos = con;
        }
    }
    if exactos.len() > 1 {
        let g = norm_rango(&l.grado);
        let mismo: Vec<usize> = exactos.iter().copied().filter(|&i| norm_rango(ix.personas[i].grado()) == g).collect();
        if !mismo.is_empty() {
            exactos = mismo;
        }
    }
    let id_de = |i: usize| ix.personas[i].id;
    if exactos.len() == 1 {
        let id = id_de(exactos[0]);
        return if ids.contains(&id) { Ident { id: Some(id), ..Default::default() } } else { Ident { candidatos: vec![id], ..Default::default() } };
    }
    if exactos.len() > 1 {
        let en_bu: Vec<i64> = exactos.iter().map(|&i| id_de(i)).filter(|id| ids.contains(id)).collect();
        if en_bu.len() == 1 {
            return Ident { id: Some(en_bu[0]), ..Default::default() };
        }
        let rep = en_bu.len() > 1;
        let candidatos = if en_bu.is_empty() { exactos.iter().map(|&i| id_de(i)).collect() } else { en_bu };
        return Ident { candidatos, repetido: rep, ..Default::default() };
    }
    let viejos: Vec<i64> = todos.iter().copied().filter(|&i| ids.contains(&id_de(i)) && ix.anteriores[i].iter().any(|x| *x == n)).map(id_de).collect();
    if !viejos.is_empty() {
        return Ident { candidatos: viejos, anterior: true, ..Default::default() };
    }
    // Sin coincidencia exacta: ¿se parece a alguien de la BU? (mal escrito, abreviado)
    let parecidos: Vec<i64> = todos
        .iter()
        .copied()
        .filter(|&i| ids.contains(&id_de(i)))
        .filter(|&i| {
            let b = &ix.planos[i].0;
            if b.is_empty() {
                return false;
            }
            let (corto, largo) = if n.len() <= b.len() { (&n, b) } else { (b, &n) };
            let minimo = n.len().min(b.len());
            (corto.len() >= 4 && largo.starts_with(corto.as_str())) || (minimo >= 3 && distancia(&n, b) <= if minimo >= 7 { 2 } else { 1 })
        })
        .map(id_de)
        .collect();
    Ident { candidatos: parecidos, ..Default::default() }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Efecto {
    pub miembro_id: i64,
    pub anio: i32,
    pub mes: u32,
    pub columna: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pendiente {
    pub informe: String,
    pub link: String,
    pub columna: String,
    pub anio: i32,
    pub mes: u32,
    pub linea: String,
    pub nombre: String,
    pub grado: String,
    pub alias: String,
    pub candidatos: Vec<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub efectos: Vec<Efecto>,
    pub pendientes: Vec<Pendiente>,
    pub informes_bu: usize,
}

/// Qué suma y qué queda como petición en la BU según los informes de una revisión (Misión y Entrenamiento BU).
/// - Misión: solo suma a quien coincide con un miembro de la BU; si coincide con un nombre anterior (o con varios) queda
///   como petición y el resto se ignora.
/// - Entrenamiento BU: participa solo gente de la BU, así que el que no coincide queda como petición.
///
/// `resultado`: la lista de la revisión; si ahí se confirmó que un nombre viejo es de alguien (`era`), suma directo a esa persona.
pub fn plan_bu(informes: &[InformeAsc], leidos: &[Leido], ix: &Indice, plantel: &[FilaPlantel], por_defecto: NaiveDate, resultado: &[PersonaAsc]) -> Plan {
    let era: HashMap<String, i64> = resultado.iter().flat_map(|p| p.era.iter().map(|e| (e.n.clone(), e.id))).collect();
    let mut plan = Plan::default();
    for (inf, leido) in informes.iter().zip(leidos) {
        let Some(columna) = actividad(&actividad_informe(inf)).and_then(|a| a.bu) else { continue };
        plan.informes_bu += 1;
        let fecha = fecha_informe(inf, Some(por_defecto));
        let (anio, mes) = (fecha.year(), fecha.month());
        let ids = ids_bu_del_mes(plantel, anio, mes);
        let mut usados = HashSet::new();
        let mut pedidos = HashSet::new();
        for l in &leido.lineas {
            let mut r = identificar(l, ix, &ids);
            if r.id.is_none() {
                if let Some(c) = era.get(&plano(&l.nombre)) {
                    if ids.contains(c) {
                        r = Ident { id: Some(*c), ..Default::default() };
                    }
                }
            }
            if let Some(id) = r.id {
                if usados.insert(id) {
                    plan.efectos.push(Efecto { miembro_id: id, anio, mes, columna: columna.into() });
                }
                continue;
            }
            if columna == "misiones" && !r.repetido && !r.anterior {
                continue;
            }
            if !pedidos.insert(plano(&l.nombre)) {
                continue;
            }
            plan.pendientes.push(Pendiente {
                informe: if inf.titulo.is_empty() { leido.titulo.clone() } else { inf.titulo.clone() },
                link: inf.link.clone(),
                columna: columna.into(),
                anio,
                mes,
                linea: format!("{} {}{}", l.grado, l.nombre, if l.alias.is_empty() { String::new() } else { format!(" ({})", l.alias) }),
                nombre: l.nombre.clone(),
                grado: l.grado.clone(),
                alias: l.alias.clone(),
                candidatos: r.candidatos.clone(),
            });
        }
    }
    plan
}

/// "2 misiones · 1 entrenamiento BU"
pub fn texto_act_bu(por: &HashMap<String, i64>) -> String {
    let mut v = vec![];
    if let Some(&n) = por.get("misiones").filter(|n| **n > 0) {
        v.push(plural(n, "misión", "misiones"));
    }
    if let Some(&n) = por.get("ent_bu_part").filter(|n| **n > 0) {
        v.push(plural(n, "entrenamiento BU", "entrenamientos BU"));
    }
    v.join(" · ")
}

/// Peticiones agrupadas por nombre: (nombre, grado, por columna).
pub fn agrupar_peticiones(lista: &[Pendiente]) -> Vec<(String, String, HashMap<String, i64>)> {
    let mut orden: Vec<String> = vec![];
    let mut g: HashMap<String, (String, String, HashMap<String, i64>)> = HashMap::new();
    for x in lista {
        let k = plano(&x.nombre);
        let e = g.entry(k.clone()).or_insert_with(|| {
            orden.push(k.clone());
            (x.nombre.clone(), x.grado.clone(), HashMap::new())
        });
        if !x.grado.is_empty() {
            e.1 = x.grado.clone();
        }
        *e.2.entry(x.columna.clone()).or_insert(0) += 1;
    }
    orden.into_iter().filter_map(|k| g.remove(&k)).collect()
}

/// Efectos ya aplicados (`efectos_bu` de la revisión): (miembro, columna).
pub fn efectos_guardados(v: &serde_json::Value) -> Vec<Efecto> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    Some(Efecto {
                        miembro_id: e.get("miembro_id")?.as_i64()?,
                        anio: e.get("anio").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
                        mes: e.get("mes").and_then(|x| x.as_i64()).unwrap_or(0) as u32,
                        columna: e.get("columna").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Actividad BU de una revisión, en palabras: a quiénes se suma (o se sumó) y qué nombres quedan para revisar.
pub fn texto_bu(efectos: &[Efecto], pendientes: &[Pendiente], ix: &Indice, verificada: bool) -> Option<AnyView> {
    if efectos.is_empty() && pendientes.is_empty() {
        return None;
    }
    let mut g: Vec<(i64, HashMap<String, i64>)> = vec![];
    for e in efectos {
        match g.iter_mut().find(|x| x.0 == e.miembro_id) {
            Some(x) => *x.1.entry(e.columna.clone()).or_insert(0) += 1,
            None => g.push((e.miembro_id, HashMap::from([(e.columna.clone(), 1)]))),
        }
    }
    let desconocido = Miembro { nombre: "Desconocido".into(), ..Default::default() };
    let mut filas: Vec<(Miembro, HashMap<String, i64>)> = g.into_iter().map(|(id, por)| (ix.por_id(id).cloned().unwrap_or_else(|| desconocido.clone()), por)).collect();
    filas.sort_by(|a, b| comparar_rango(&a.0, &b.0));
    let lista = |xs: Vec<(String, String, HashMap<String, i64>)>| {
        let n = xs.len();
        xs.into_iter()
            .enumerate()
            .map(|(i, (grado, nombre, por))| {
                view! { <b>{format!("{grado} {nombre}")}</b>" "<span class="tenue">{format!("({})", texto_act_bu(&por))}</span>{(i + 1 < n).then_some(", ")} }
            })
            .collect_view()
    };
    let suman: Vec<_> = filas.into_iter().map(|(m, por)| (m.grado().to_string(), m.nombre, por)).collect();
    let pets: Vec<_> = agrupar_peticiones(pendientes).into_iter().map(|(n, gr, por)| (gr, n, por)).collect();
    Some(
        view! {
            <div class="asc-bu">
                {(!suman.is_empty()).then(|| view! {
                    <p>{if verificada { "Se cargaron" } else { "Se están cargando" }}" actividades para la subdivisión "<strong>"Blackout Unit"</strong>" a: "{lista(suman)}"."</p>
                })}
                {(!pets.is_empty()).then(|| view! {
                    <p class="asc-bu-pet">"Los siguientes nombres no coincidieron con un miembro de la BU y están para revisar: "{lista(pets)}"."</p>
                })}
            </div>
        }
        .into_any(),
    )
}

/// Calcula y guarda lo que una revisión verificada suma en la BU. Devuelve el texto para el aviso ("" si no sumó nada).
pub async fn aplicar(id: i64, informes: &[InformeAsc], creada: NaiveDate, resultado: &[PersonaAsc]) -> Result<String, Error> {
    let (personas, plantel) = futures::join!(crate::api::listar_personas(), plantel_bu());
    let ix = Indice::nuevo(personas?);
    let plantel = plantel?;
    let leidos: Vec<Leido> = informes.iter().map(|i| super::lector::leer_informe(&i.texto)).collect();
    let plan = plan_bu(informes, &leidos, &ix, &plantel, creada, resultado);
    let sumados: i64 = rpc("aplicar_bu_revision", json!({ "p_revision": id, "p_efectos": plan.efectos, "p_pendientes": plan.pendientes })).await?;
    let n_pet = agrupar_peticiones(&plan.pendientes).len() as i64;
    Ok(if sumados > 0 || n_pet > 0 {
        format!(
            "Actividad BU: {}{}",
            plural(sumados, "actividad sumada", "actividades sumadas"),
            if n_pet > 0 { format!(" y {} como petición.", plural(n_pet, "nombre quedó", "nombres quedaron")) } else { ".".into() }
        )
    } else {
        String::new()
    })
}
