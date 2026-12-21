//! Peticiones de la BU (rango web >= 6 o admin): actividades de informes cuyo nombre no coincidió con un miembro de la BU.

use std::collections::HashSet;
use std::sync::Arc;

use leptos::prelude::*;
use leptos::task::spawn_local;

use super::datos::{self, Pendiente};
use super::{cargar, es_grado_tropa, hoy_am, Ctx};
use crate::modelos::{ordenar_miembros, Miembro};
use crate::sb::realtime::suscribir_vista;
use crate::ui::{abrir_modal, aviso, aviso_error, fallo};
use crate::util::{self, nombre_mes, nombre_plano, plural};

/// Peticiones agrupadas por nombre (`agruparPeticiones`).
#[derive(Clone, Debug, PartialEq)]
struct Grupo {
    k: String,
    nombre: String,
    grado: String,
    items: Vec<Pendiente>,
    misiones: i64,
    ent_bu_part: i64,
    candidatos: Vec<i64>,
}

fn agrupar(lista: &[Pendiente]) -> Vec<Grupo> {
    let mut g: Vec<Grupo> = vec![];
    for x in lista {
        let k = nombre_plano(&x.nombre);
        let i = match g.iter().position(|p| p.k == k) {
            Some(i) => i,
            None => {
                g.push(Grupo {
                    k: k.clone(),
                    nombre: x.nombre.clone(),
                    grado: x.grado.clone(),
                    items: vec![],
                    misiones: 0,
                    ent_bu_part: 0,
                    candidatos: vec![],
                });
                g.len() - 1
            }
        };
        let p = &mut g[i];
        if !x.grado.is_empty() {
            p.grado = x.grado.clone();
        }
        p.items.push(x.clone());
        match x.columna.as_str() {
            "misiones" => p.misiones += 1,
            "ent_bu_part" => p.ent_bu_part += 1,
            _ => {}
        }
        for id in &x.candidatos {
            if !p.candidatos.contains(id) {
                p.candidatos.push(*id);
            }
        }
    }
    g
}

/// "2 misiones · 1 entrenamiento BU"
fn texto_act_bu(g: &Grupo) -> String {
    let mut partes = vec![];
    if g.misiones > 0 {
        partes.push(plural(g.misiones, "misión", "misiones"));
    }
    if g.ent_bu_part > 0 {
        partes.push(plural(g.ent_bu_part, "entrenamiento BU", "entrenamientos BU"));
    }
    partes.join(" · ")
}

#[component]
pub(crate) fn BotonPeticiones(ctx: Ctx) -> impl IntoView {
    let lista = RwSignal::new(Vec::<Pendiente>::new());
    let recargar = move || {
        spawn_local(async move {
            let v = datos::pendientes_bu().await.unwrap_or_default();
            lista.try_set(v);
        });
    };
    recargar();
    suscribir_vista(&["bu_pendientes"], recargar);
    let n = move || lista.with(|l| agrupar(l).len());
    view! {
        <button class={move || if n() > 0 { "btn chico btn-peticiones con-avisos" } else { "btn chico btn-peticiones" }} id="btn-peticiones"
            title={move || if n() > 0 { "Se intentaron cargar actividades y no se encontró un miembro de la BU válido" } else { "No hay peticiones" }}
            on:click=move |_| abrir(ctx, lista)>
            "🔔 Peticiones"
            {move || (n() > 0).then(|| view! { " "<span class="menu-contador">{n()}</span> })}
        </button>
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Gente {
    /// Personas activas (legión + tropas).
    personas: Vec<Miembro>,
    en_bu: HashSet<i64>,
}

fn abrir(ctx: Ctx, lista: RwSignal<Vec<Pendiente>>) {
    // Mejora: reutiliza las personas de la hoja (el original volvía a bajar todo) y la BU del mes en curso.
    let personas: Vec<Miembro> = ctx
        .datos
        .with_untracked(|d| d.as_ref().map(|d| d.personas_hoy.iter().filter(|p| p.activo).cloned().collect()))
        .unwrap_or_default();
    let gente = RwSignal::new(None::<Gente>);
    spawn_local(async move {
        let (a, m) = hoy_am();
        let personas = if personas.is_empty() {
            match crate::api::listar_personas().await {
                Ok(v) => v.into_iter().filter(|p| p.activo).collect(),
                Err(e) => {
                    fallo(&e);
                    return;
                }
            }
        } else {
            personas
        };
        match datos::ids_bu_del_mes(a, m).await {
            Ok(en_bu) => {
                gente.try_set(Some(Gente { personas, en_bu }));
            }
            Err(e) => fallo(&e),
        }
    });
    abrir_modal("Peticiones de la BU", "", move || view! { <Lista ctx=ctx lista=lista gente=gente/> }.into_any());
}

fn opcion(p: &Miembro) -> impl IntoView {
    let t = format!(
        "{} {}{}",
        if p.grado().is_empty() { "—" } else { p.grado() },
        p.nombre,
        if p.tiene_iconico() { format!(" ({})", p.nombre_iconico.clone().unwrap_or_default()) } else { String::new() }
    );
    view! { <option value=p.id.to_string()>{t}</option> }
}

#[component]
fn Lista(ctx: Ctx, lista: RwSignal<Vec<Pendiente>>, gente: RwSignal<Option<Gente>>) -> impl IntoView {
    move || {
        let Some(g) = gente.get() else {
            return view! { <div class="vacio-chico">"Cargando…"</div> }.into_any();
        };
        let grupos = lista.with(|l| agrupar(l));
        if grupos.is_empty() {
            return view! { <div id="lista-peticiones"><p class="vacio-chico">"No hay peticiones."</p></div> }.into_any();
        }
        let mut en_bu: Vec<Miembro> = g.personas.iter().filter(|p| g.en_bu.contains(&p.id)).cloned().collect();
        let mut fuera: Vec<Miembro> = g.personas.iter().filter(|p| !g.en_bu.contains(&p.id)).cloned().collect();
        ordenar_miembros(&mut en_bu);
        ordenar_miembros(&mut fuera);
        let (en_bu, fuera) = (Arc::new(en_bu), Arc::new(fuera));
        view! {
            <div id="lista-peticiones">
                <p class="ayuda" style="margin-top:0">
                    "Se intentaron cargar estas actividades y no se encontró un miembro de la BU válido. Asignalas a alguien de la BU, agregá a la persona, o rechazalas."
                </p>
                {grupos.into_iter().map(|gr| grupo(ctx, lista, gente, gr, en_bu.clone(), fuera.clone())).collect_view()}
            </div>
        }
        .into_any()
    }
}

fn grupo(ctx: Ctx, lista: RwSignal<Vec<Pendiente>>, gente: RwSignal<Option<Gente>>, g: Grupo, en_bu: Arc<Vec<Miembro>>, fuera: Arc<Vec<Miembro>>) -> impl IntoView {
    let sel_asignar = NodeRef::<leptos::html::Select>::new();
    let sel_agregar = NodeRef::<leptos::html::Select>::new();
    let ocupado = RwSignal::new(false);
    let posibles: Vec<Miembro> = g.candidatos.iter().filter_map(|id| en_bu.iter().find(|p| p.id == *id).cloned()).collect();
    let conocidos: Vec<Miembro> = fuera.iter().filter(|p| nombre_plano(&p.nombre) == g.k || g.candidatos.contains(&p.id)).cloned().collect();
    let que = texto_act_bu(&g);
    let es_tropa = es_grado_tropa(&g.grado);
    let g2 = g.clone();
    let resolver = move |accion: &'static str| {
        let g = g2.clone();
        let mut accion = accion;
        let mut mid = None;
        if accion != "rechazar" {
            let sel = if accion == "asignar" { sel_asignar } else { sel_agregar };
            let v = sel.get_untracked().map(|s| s.value()).unwrap_or_default();
            if v.is_empty() {
                aviso_error("Elegí a quién corresponde.");
                return;
            }
            if v == "nueva" {
                accion = "crear";
            } else {
                mid = v.parse::<i64>().ok();
            }
        }
        ocupado.set(true);
        spawn_local(async move {
            let ids: Vec<i64> = g.items.iter().map(|x| x.id).collect();
            match datos::resolver_peticion(&ids, accion, mid, &g.nombre, &g.grado).await {
                Ok(id) => {
                    let que = texto_act_bu(&g);
                    let quien = gente
                        .try_with_untracked(|x| x.as_ref().and_then(|x| x.personas.iter().find(|p| Some(p.id) == mid).map(|p| p.nombre.clone())))
                        .flatten()
                        .unwrap_or_else(|| g.nombre.clone());
                    aviso(match accion {
                        "rechazar" => format!("Petición de {} rechazada.", g.nombre),
                        "asignar" => format!("{quien}: {que}."),
                        _ => format!("{quien} ahora está en la BU: {que}."),
                    });
                    // Ya es de la BU: queda disponible para las otras peticiones del modal.
                    if accion == "agregar" || accion == "crear" {
                        let pid = mid.or(id);
                        gente.try_update(|x| {
                            if let (Some(x), Some(pid)) = (x, pid) {
                                if !x.personas.iter().any(|p| p.id == pid) {
                                    x.personas.push(Miembro { id: pid, nombre: g.nombre.clone(), grado: Some(g.grado.clone()), activo: true, tropa: true, ..Default::default() });
                                }
                                x.en_bu.insert(pid);
                            }
                        });
                        crate::estado::invalidar_bu();
                    }
                    lista.try_update(|l| l.retain(|x| !ids.contains(&x.id)));
                    datos::invalidar_actuales_bu();
                    cargar(ctx, true).await;
                }
                Err(e) => {
                    fallo(&e);
                    ocupado.try_set(false);
                }
            }
        });
    };
    let (r1, r2, r3) = (resolver.clone(), resolver.clone(), resolver);
    view! {
        <div class="peticion" data-k=g.k.clone()>
            <div class="peticion-cab">
                <div><strong>{format!("{} {}", g.grado, g.nombre)}</strong><span class="etiqueta">{que}</span></div>
                <button class="btn chico peligro" data-pet="rechazar" disabled=move || ocupado.get() on:click=move |_| r1("rechazar")>"Rechazar"</button>
            </div>
            <div class="peticion-inf">
                {g.items.iter().enumerate().map(|(i, x)| {
                    let link = x.link.clone();
                    let txt = format!("{} · {} {}", if x.informe.is_empty() { "Informe" } else { x.informe.as_str() }, nombre_mes(x.mes), x.anio);
                    view! {
                        {(i > 0).then(|| view! { <br/> })}
                        {txt}
                        // Mejora de seguridad: solo links https (el original aceptaba `javascript:`).
                        {util::url_segura(&link).then(|| view! { " · "<a href=link target="_blank" rel="noopener noreferrer">"ver informe ↗"</a> })}
                    }
                }).collect_view()}
            </div>
            <div class="peticion-fila">
                <span>"Asignar a"</span>
                <select class="entrada" data-sel="asignar" aria-label="Miembro de la BU" node_ref=sel_asignar>
                    {if posibles.is_empty() {
                        view! { <option value="">"Elegí un miembro de la BU…"</option> }.into_any()
                    } else {
                        view! { <optgroup label="Parecidos">{posibles.iter().map(opcion).collect_view()}</optgroup> }.into_any()
                    }}
                    <optgroup label="Miembros de la BU">{en_bu.iter().map(opcion).collect_view()}</optgroup>
                </select>
                <button class="btn chico primario" data-pet="asignar" disabled=move || ocupado.get() on:click=move |_| r2("asignar")>"Asignar"</button>
            </div>
            <div class="peticion-fila">
                <span>"Agregar a la BU"</span>
                <select class="entrada" data-sel="agregar" aria-label="Persona que entra a la BU" node_ref=sel_agregar>
                    {(!conocidos.is_empty()).then(|| view! { <optgroup label="Mismo nombre">{conocidos.iter().map(opcion).collect_view()}</optgroup> })}
                    {if es_tropa {
                        Some(view! { <option value="nueva">{format!("Tropa nueva: {} {}", g.grado, g.nombre)}</option> }.into_any())
                    } else if conocidos.is_empty() {
                        Some(view! { <option value="">"Elegí a la persona…"</option> }.into_any())
                    } else {
                        None
                    }}
                    <optgroup label="Legión y tropas fuera de la BU">{fuera.iter().map(opcion).collect_view()}</optgroup>
                </select>
                <button class="btn chico" data-pet="agregar" disabled=move || ocupado.get() on:click=move |_| r3("agregar")>"Agregar"</button>
            </div>
        </div>
    }
}
