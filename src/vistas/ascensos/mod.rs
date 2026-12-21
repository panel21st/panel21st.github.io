//! Herramienta de ascensos: contar la participación de tropas (Soldados y/o Cabos) en actividades a partir de los informes
//! pegados de Discord, armar una revisión, corregirla entre todos y verificarla (queda fija en el historial). Al verificar,
//! las Misiones y los Entrenamientos BU suman en la planilla de Actividad BU.
//!
//! Rutas: `#/ascensos` (Nueva revisión) · `?ver=pendientes` (Sin verificar) · `?ver=historial` (Historial) · `?id=N` (detalle).

pub mod bu;
pub mod comun;
mod detalle;
pub mod lector;
mod nueva;

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;

#[allow(unused_imports)]
use crate::estado::Ruta;
use crate::sb::realtime::suscribir_vista;
use crate::sb::rest::de;
use crate::ui::{hay_modal, Vacio};
use crate::util::{hace_cuanto, ir_a};
use comun::{fecha_hora, perfiles_cortos, Datos, Revision};
use lector::titulo_revision;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct EstadoRev {
    estado: String,
}

#[component]
pub fn Ascensos(ruta: Ruta) -> impl IntoView {
    let id = ruta.param("id").and_then(|x| x.parse::<i64>().ok()).filter(|x| *x > 0);
    let pestana = ruta.param("ver").unwrap_or_else(|| "nueva".into());
    let datos: RwSignal<Option<Datos>> = RwSignal::new(None);
    spawn_local(async move {
        let (p, f) = futures::join!(crate::api::listar_personas(), perfiles_cortos());
        datos.try_set(Some(Datos::nuevo(p.unwrap_or_default(), f)));
    });
    move || match (datos.get(), id) {
        (None, _) => view! { <Vacio texto="Cargando…"/> }.into_any(),
        (Some(d), Some(id)) => view! { <detalle::Detalle id=id datos=d/> }.into_any(),
        (Some(d), None) => view! { <Pestanas pestana=pestana.clone() datos=d/> }.into_any(),
    }
}

#[component]
fn Pestanas(pestana: String, datos: Datos) -> impl IntoView {
    // Para los contadores alcanza con el estado (el original bajaba todas las revisiones con sus informes).
    let cuentas = RwSignal::new((0usize, 0usize));
    let lista: RwSignal<Option<Result<Vec<Revision>, String>>> = RwSignal::new(None);
    let p = pestana.clone();
    let cargar = move || {
        let p = p.clone();
        spawn_local(async move {
            let e: Result<Vec<EstadoRev>, _> = de("ascensos_revisiones").select("estado").order("id", true).todos().await;
            if let Ok(e) = e {
                cuentas.try_set((e.iter().filter(|x| x.estado == "borrador").count(), e.iter().filter(|x| x.estado == "verificada").count()));
            }
            if p != "nueva" {
                let estado = if p == "pendientes" { "borrador" } else { "verificada" };
                let r: Result<Vec<Revision>, _> = de("ascensos_revisiones")
                    .select("id,titulo,revision,informes,resultado,estado,creado_por,creado_en,actualizado_en,verificado_por,verificado_en")
                    .eq("estado", estado)
                    .order("creado_en", false)
                    .order("id", false)
                    .todos()
                    .await;
                lista.try_set(Some(r.map_err(|e| e.mensaje)));
            }
        });
    };
    cargar();
    let c2 = cargar.clone();
    suscribir_vista(&["ascensos_revisiones"], move || {
        if !hay_modal() {
            c2();
        }
    });
    let activa = |x: &str| if pestana == x { "activa" } else { "" };
    let cuerpo = if pestana == "nueva" {
        view! { <nueva::Nueva datos=datos.clone()/> }.into_any()
    } else {
        let historial = pestana == "historial";
        let d = datos.clone();
        (move || match lista.get() {
            None => view! { <Vacio texto="Cargando…"/> }.into_any(),
            Some(Err(e)) => view! { <Vacio texto=e/> }.into_any(),
            Some(Ok(l)) if l.is_empty() => view! {
                <div class="vacio">{if historial { "Todavía no hay revisiones verificadas." } else { "No hay revisiones esperando verificación." }}</div>
            }
            .into_any(),
            Some(Ok(l)) => tabla_revisiones(l, historial, &d).into_any(),
        })
        .into_any()
    };
    view! {
        <div class="pestanas-vista">
            <a href="#/ascensos" class=activa("nueva")>"Nueva revisión"</a>
            <a href="#/ascensos?ver=pendientes" class=activa("pendientes")>"Sin verificar "<span class="etiqueta">{move || cuentas.get().0}</span></a>
            <a href="#/ascensos?ver=historial" class=activa("historial")>"Historial de ascensos "<span class="etiqueta">{move || cuentas.get().1}</span></a>
        </div>
        <div id="asc-cuerpo">{cuerpo}</div>
    }
}

fn tabla_revisiones(l: Vec<Revision>, historial: bool, d: &Datos) -> impl IntoView {
    let filas = l
        .into_iter()
        .map(|r| {
            let id = r.id;
            let titulo = if r.titulo.is_empty() { format!("Revisión #{id}") } else { r.titulo.clone() };
            view! {
                <tr class="fila-link" on:click=move |_| ir_a(&format!("#/ascensos?id={id}"))>
                    <td class="v-nombre"><a href=format!("#/ascensos?id={id}")>{titulo}</a></td>
                    <td>{titulo_revision(&r.revision)}</td>
                    <td class="num">{r.resultado.len()}</td><td class="num">{r.informes.len()}</td>
                    <td>{d.autor(&r.creado_por)}</td><td class="tenue">{fecha_hora(&r.creado_en)}</td>
                    {if historial {
                        view! {
                            <td>{d.autor(&r.verificado_por)}</td>
                            <td class="tenue">{fecha_hora(r.verificado_en.as_deref().unwrap_or(""))}</td>
                        }.into_any()
                    } else {
                        view! { <td class="tenue">{hace_cuanto(&r.actualizado_en)}</td> }.into_any()
                    }}
                </tr>
            }
        })
        .collect_view();
    view! {
        <div class="envoltorio-tabla"><table class="datos tabla-vista asc-revisiones"><thead><tr>
            <th data-ancho-min="180" data-sin-cortar="">"Revisión"</th><th>"Cuenta a"</th><th class="num">"Personas"</th><th class="num">"Informes"</th>
            <th data-ancho-min="140">"Cargada por"</th><th>"Guardada"</th>
            {if historial {
                view! { <th data-ancho-min="140">"Verificada por"</th><th>"Verificada"</th> }.into_any()
            } else {
                view! { <th>"Última edición"</th> }.into_any()
            }}
        </tr></thead><tbody>{filas}</tbody></table></div>
    }
}
