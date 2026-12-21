//! Retratos pre-renderizados (`img/escalafon/*.webp`): el del icónico, el de la BU y siempre el Galactic Marine.

use std::collections::HashSet;

use leptos::prelude::*;

use crate::config::{RETRATOS_ALIAS, RETRATOS_ICONICOS};
use crate::modelos::Miembro;

#[derive(Clone, Debug, PartialEq)]
pub struct Modelo {
    /// iconico | bu | gm
    pub clave: &'static str,
    pub nombre: String,
    pub src: String,
}

/// Modelos que puede usar un miembro: su icónico (si tiene modelo), el de la BU (si está en la BU) y el GM.
pub fn modelos_de(m: &Miembro, ids_bu: &HashSet<i64>) -> Vec<Modelo> {
    let mut l = vec![];
    if m.tiene_iconico() {
        let n = m.nombre_iconico.clone().unwrap_or_default();
        let mut k = n.trim().to_lowercase().split_whitespace().collect::<Vec<_>>().join("_");
        if let Some((_, a)) = RETRATOS_ALIAS.iter().find(|(x, _)| *x == k) {
            k = a.to_string();
        }
        if RETRATOS_ICONICOS.contains(&k.as_str()) {
            l.push(Modelo { clave: "iconico", nombre: n.trim().to_string(), src: format!("img/escalafon/{k}.webp") });
        }
    }
    if ids_bu.contains(&m.id) {
        l.push(Modelo { clave: "bu", nombre: "Blackout Unit".into(), src: "img/escalafon/bu.webp".into() });
    }
    l.push(Modelo { clave: "gm", nombre: "Galactic Marine".into(), src: "img/escalafon/gm.webp".into() });
    l
}

/// El que eligió el miembro si lo tiene disponible; si no, el primero (icónico > BU > GM).
pub fn retrato_de(m: &Miembro, ids_bu: &HashSet<i64>) -> Modelo {
    let mut l = modelos_de(m, ids_bu);
    let i = l.iter().position(|x| Some(x.clave) == m.modelo.as_deref()).unwrap_or(0);
    l.swap_remove(i)
}

/// `<img>` del retrato.
#[component]
pub fn ImgRetrato(miembro: Miembro, ids_bu: std::sync::Arc<HashSet<i64>>, #[prop(optional, into)] clase: String) -> impl IntoView {
    let r = retrato_de(&miembro, &ids_bu);
    view! { <img class=clase src=r.src alt="" decoding="async" loading="lazy"/> }
}
