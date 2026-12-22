//! Vistas (una por módulo del menú). `vista(id, ruta)` elige cuál dibujar.

pub mod actividad;
pub mod admin;
pub mod anuncios_cmd;
pub mod ascensos;
pub mod calendario;
pub mod debrief;
pub mod escalafon;
pub mod foro;
pub mod inactividad;
pub mod inicio;
pub mod miembros;
pub mod nombres;
pub mod notificaciones;
pub mod orden;
pub mod perfil;
pub mod planillas;
pub mod reglamento;
pub mod revision;

use leptos::prelude::*;

use crate::estado::Ruta;

pub fn vista(id: &'static str, ruta: Ruta) -> AnyView {
    match id {
        "inicio" => view! { <inicio::Inicio/> }.into_any(),
        "anuncios" => view! { <inicio::Anuncios/> }.into_any(),
        "perfil" => view! { <perfil::Perfil ruta=ruta/> }.into_any(),
        "escalafon" => view! { <escalafon::Escalafon/> }.into_any(),
        "calendario" => view! { <calendario::Calendario ruta=ruta/> }.into_any(),
        "reglamento" => view! { <reglamento::Reglamento/> }.into_any(),
        "debrief" => view! { <debrief::Debrief/> }.into_any(),
        "actividad" => view! { <actividad::RegistrarActividad ruta=ruta/> }.into_any(),
        "inactividad" => view! { <inactividad::InformarInactividad/> }.into_any(),
        "inactividades" => view! { <inactividad::Inactividades ruta=ruta/> }.into_any(),
        "foro" => view! { <foro::Foro ruta=ruta/> }.into_any(),
        "oficiales" | "suboficiales" | "elites" | "bu" => view! { <planillas::Planilla id=id ruta=ruta/> }.into_any(),
        "ascensos" => view! { <ascensos::Ascensos ruta=ruta/> }.into_any(),
        "nombres" => view! { <nombres::Nombres/> }.into_any(),
        "miembros" => view! { <miembros::Miembros ruta=ruta/> }.into_any(),
        "anuncios_cmd" => view! { <anuncios_cmd::CreadorAnuncios ruta=ruta/> }.into_any(),
        "revision" => view! { <revision::Revision ruta=ruta/> }.into_any(),
        "admin" | "usuarios" => view! { <admin::Admin pestana="usuarios" ruta=ruta/> }.into_any(),
        "logs" => view! { <admin::Admin pestana="logs" ruta=ruta/> }.into_any(),
        "herramientas" => view! { <admin::Admin pestana="herramientas" ruta=ruta/> }.into_any(),
        "enlaces" => view! { <admin::Admin pestana="enlaces" ruta=ruta/> }.into_any(),
        _ => view! { <div class="vacio">"Sección desconocida."</div> }.into_any(),
    }
}
