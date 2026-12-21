//! Cambios de nombre (`#/nombres`).
//!
//! Un buscador con desplegable. Solo se puede elegir a quien está en vigor: élites y de SGT en adelante activos en la
//! Legión, o quien figura en la BU del mes actual. Las planillas apuntan a la persona, así que muestran el nombre nuevo
//! solas. La base anota cada cambio (`cambios_nombre`).
//!
//! Mejoras: el historial pide solo los 30 que se muestran (antes 1000, 10.3.1); de los perfiles se piden solo id, nombre y
//! miembro (10.4.6); la BU sale del plantel completo, sin el corte de 1000 filas (10.3.6); autores por mapa (10.3.5).

use std::collections::HashSet;
use std::sync::Arc;

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use serde_json::json;
use wasm_bindgen::JsCast;

#[allow(unused_imports)]
use crate::estado::Ruta;
use crate::estado::app;
use crate::modelos::{ordenar_miembros, Miembro};
use crate::sb::rest::{de, rpc_sin};
use crate::ui::{aviso, aviso_error, confirmar, fallo, valor, Vacio};
use crate::util::{categoria_de_rango, es_de_legion, es_elite_sin_sgt, hoy};
use crate::vistas::ascensos::bu::{ids_bu_del_mes, plantel_bu};
use crate::vistas::ascensos::comun::{fecha_hora, perfiles_cortos, Datos};
use crate::vistas::ascensos::lector::norm_nombre;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct CambioNombre {
    id: i64,
    grado: Option<String>,
    anterior: String,
    nuevo: String,
    cambiado_por: Option<String>,
    cambiado_en: String,
}

async fn ultimos_cambios() -> Vec<CambioNombre> {
    de("cambios_nombre")
        .select("id,grado,anterior,nuevo,cambiado_por,cambiado_en")
        .order("cambiado_en", false)
        .limit(30)
        .get()
        .await
        .unwrap_or_default()
}

fn de_legion(m: &Miembro) -> bool {
    !m.tropa && m.activo && es_de_legion(m.grado(), m.elite())
}

/// Los élites que no llegan a Sargento se muestran por su especialización.
fn rango(m: &Miembro) -> String {
    if es_elite_sin_sgt(m.grado(), m.elite()) {
        m.elite().to_string()
    } else if m.grado().is_empty() {
        "—".into()
    } else {
        m.grado().to_string()
    }
}

fn etiqueta(m: &Miembro) -> String {
    format!("{} {}", rango(m), m.nombre)
}

/// Según tu rango: hasta SGTM, de Subteniente en adelante · oficiales y comandantes, de Capitán en adelante
/// (la base lo vuelve a controlar).
fn puedo_cambiar(m: &Miembro) -> bool {
    let oficial = matches!(categoria_de_rango(m.grado()), Some("oficiales") | Some("comandantes"));
    app().mi_rango() >= if oficial { 5 } else { 4 }
}

fn espacios(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

struct Base {
    datos: Datos,
    ids_bu: HashSet<i64>,
}

#[component]
pub fn Nombres() -> impl IntoView {
    let base: RwSignal<Option<Result<Arc<Base>, String>>> = RwSignal::new(None);
    let personas: RwSignal<Vec<Miembro>> = RwSignal::new(vec![]);
    let cambios: RwSignal<Vec<CambioNombre>> = RwSignal::new(vec![]);
    spawn_local(async move {
        let (p, pl, c, f) = futures::join!(crate::api::listar_personas(), plantel_bu(), ultimos_cambios(), perfiles_cortos());
        match (p, pl) {
            (Ok(p), Ok(pl)) => {
                let h = hoy();
                use chrono::Datelike;
                let ids_bu = ids_bu_del_mes(&pl, h.year(), h.month());
                personas.try_set(p.clone());
                cambios.try_set(c);
                base.try_set(Some(Ok(Arc::new(Base { datos: Datos::nuevo(p, f), ids_bu }))));
            }
            (Err(e), _) | (_, Err(e)) => {
                base.try_set(Some(Err(e.mensaje)));
            }
        }
    });
    move || match base.get() {
        None => view! { <Vacio texto="Cargando…"/> }.into_any(),
        Some(Err(e)) => view! { <Vacio texto=e/> }.into_any(),
        Some(Ok(b)) => pagina(b, personas, cambios).into_any(),
    }
}

fn pagina(b: Arc<Base>, personas: RwSignal<Vec<Miembro>>, cambios: RwSignal<Vec<CambioNombre>>) -> impl IntoView {
    let puede = app().mi_rango() >= 4;
    let b2 = b.clone();
    let historial = move || {
        let c = cambios.get();
        if c.is_empty() {
            return view! { <div class="vacio-chico">"Todavía no hay cambios."</div> }.into_any();
        }
        c.into_iter()
            .map(|x| {
                view! {
                    <div class="nom-cambio">
                        <div><span class="tenue">{x.grado.clone().unwrap_or_default()}</span>" "<s>{x.anterior.clone()}</s>" → "<strong>{x.nuevo.clone()}</strong></div>
                        <small class="tenue">{format!("{} · {}", b2.datos.autor(&x.cambiado_por), fecha_hora(&x.cambiado_en))}</small>
                    </div>
                }
            })
            .collect_view()
            .into_any()
    };
    view! {
        <div class="nom-pagina">
            <section class="tarjeta nom-tarjeta">
                <header class="nom-cabecera"><span class="nom-icono" inner_html=crate::config::svg_icono("nombres", "✎")></span>
                    <div><h2>"Cambiar un nombre"</h2><p>"El nombre nuevo se actualiza en toda la web, también en Actividad BU."</p></div></header>
                {if puede {
                    selector(b.clone(), personas, cambios).into_any()
                } else {
                    view! { <p class="nom-bloqueado">"Los nombres los pueden cambiar los oficiales, de Subteniente en adelante."</p> }.into_any()
                }}
            </section>
            <section class="tarjeta nom-tarjeta"><div class="nom-hist-cab"><h3>"Últimos cambios"</h3></div><div id="nom-cambios">{historial}</div></section>
        </div>
    }
}

/// Lleva la opción marcada a la vista dentro de la lista (como `scrollIntoView({block:'nearest'})`).
fn mostrar_marcada(ops: &web_sys::HtmlElement) {
    let Ok(Some(o)) = ops.query_selector(".nom-op.marcada") else { return };
    let Ok(o) = o.dyn_into::<web_sys::HtmlElement>() else { return };
    let (arriba, alto) = (o.offset_top(), o.offset_height());
    let (vista, alto_vista) = (ops.scroll_top(), ops.client_height());
    if arriba < vista {
        ops.set_scroll_top(arriba);
    } else if arriba + alto > vista + alto_vista {
        ops.set_scroll_top(arriba + alto - alto_vista);
    }
}

fn selector(b: Arc<Base>, personas: RwSignal<Vec<Miembro>>, cambios: RwSignal<Vec<CambioNombre>>) -> impl IntoView {
    let texto = RwSignal::new(String::new());
    let filtro = RwSignal::new(String::new());
    let abierto = RwSignal::new(false);
    let elegido: RwSignal<Option<Miembro>> = RwSignal::new(None);
    let marcado: RwSignal<Option<usize>> = RwSignal::new(None);
    let nuevo = RwSignal::new(String::new());
    let ocupado = RwSignal::new(false);
    let buscar_ref = NodeRef::<leptos::html::Input>::new();
    let ops_ref = NodeRef::<leptos::html::Div>::new();
    let nombre_ref = NodeRef::<leptos::html::Input>::new();
    let ids_bu = Arc::new(b.ids_bu.clone());

    // Elegibles en orden, agrupados (Legión primero, después Tropas de la BU), filtrados por el texto.
    let ib = ids_bu.clone();
    let visibles = Memo::new(move |_| {
        let t = norm_nombre(&filtro.get());
        let mut l: Vec<Miembro> = personas.with(|ps| ps.iter().filter(|m| (de_legion(m) || ib.contains(&m.id)) && puedo_cambiar(m)).cloned().collect());
        ordenar_miembros(&mut l);
        l.retain(|m| {
            let iconico = if m.tiene_iconico() { m.nombre_iconico.clone().unwrap_or_default() } else { String::new() };
            norm_nombre(&format!("{} {} {} {} {}", rango(m), m.grado(), m.nombre, m.nombres_anteriores.join(" "), iconico)).contains(&t)
        });
        let (mut a, b): (Vec<Miembro>, Vec<Miembro>) = l.into_iter().partition(de_legion);
        a.extend(b);
        a
    });
    let refrescar_marca = move || {
        spawn_local(async move {
            gloo_timers::future::TimeoutFuture::new(0).await;
            if let Some(o) = ops_ref.get_untracked() {
                mostrar_marcada(&o);
            }
        });
    };
    let abrir = move |t: String| {
        filtro.set(t.clone());
        let n = visibles.with_untracked(|v| v.len());
        marcado.set((!norm_nombre(&t).is_empty() && n > 0).then_some(0));
        abierto.set(true);
        refrescar_marca();
    };
    let cerrar = move || {
        abierto.set(false);
        if let Some(m) = elegido.get_untracked() {
            texto.set(etiqueta(&m));
        }
    };
    let elegir = move |m: Miembro| {
        nuevo.set(m.nombre.clone());
        elegido.set(Some(m));
        cerrar();
        spawn_local(async move {
            gloo_timers::future::TimeoutFuture::new(0).await;
            if let Some(i) = nombre_ref.get_untracked() {
                let _ = i.focus();
                i.select();
            }
        });
    };
    let limpiar = move || {
        elegido.set(None);
        texto.set(String::new());
        nuevo.set(String::new());
    };
    let texto_abrir = move || if elegido.get_untracked().is_some() { String::new() } else { texto.get_untracked() };

    let on_keydown = move |ev: web_sys::KeyboardEvent| match ev.key().as_str() {
        "ArrowDown" | "ArrowUp" => {
            ev.prevent_default();
            if !abierto.get_untracked() {
                return abrir(texto_abrir());
            }
            let n = visibles.with_untracked(|v| v.len());
            if n == 0 {
                return;
            }
            let paso: i64 = if ev.key() == "ArrowDown" { 1 } else { -1 };
            let actual = marcado.get_untracked().map(|x| x as i64).unwrap_or(-1);
            marcado.set(Some((actual + paso).clamp(0, n as i64 - 1) as usize));
            refrescar_marca();
        }
        "Enter" => {
            ev.prevent_default();
            if abierto.get_untracked() {
                if let Some(m) = marcado.get_untracked().and_then(|i| visibles.with_untracked(|v| v.get(i).cloned())) {
                    elegir(m);
                }
            }
        }
        "Escape" => cerrar(),
        _ => {}
    };

    let ib = ids_bu.clone();
    let opciones = move || {
        let v = visibles.get();
        if v.is_empty() {
            return view! { <div class="vacio-chico">"No hay nadie con ese nombre."</div> }.into_any();
        }
        let mut out = vec![];
        let mut grupo_actual: Option<bool> = None;
        for (i, m) in v.into_iter().enumerate() {
            let leg = de_legion(&m);
            if grupo_actual != Some(leg) {
                grupo_actual = Some(leg);
                out.push(view! { <div class="nom-grupo">{if leg { "Legión" } else { "Tropas de la BU" }}</div> }.into_any());
            }
            let en_bu = ib.contains(&m.id);
            let iconico = m.tiene_iconico().then(|| m.nombre_iconico.clone().unwrap_or_default());
            let antes = (!m.nombres_anteriores.is_empty()).then(|| m.nombres_anteriores.join(", "));
            let mm = m.clone();
            out.push(
                view! {
                    <div class="nom-op" class:marcada=move || marcado.get() == Some(i) role="option" data-id=m.id
                        aria-selected=move || (marcado.get() == Some(i)).to_string() on:click=move |_| elegir(mm.clone())>
                        <span class="nom-rango">{rango(&m)}</span>
                        <span class="nom-nombre">{m.nombre.clone()}
                            {iconico.map(|x| view! { " "<small class="tenue">{format!("({x})")}</small> })}
                            {antes.map(|x| view! { " "<small class="tenue">{format!("antes {x}")}</small> })}</span>
                        {en_bu.then(|| view! { <span class="etiqueta">"BU"</span> })}
                    </div>
                }
                .into_any(),
            );
        }
        out.into_iter().collect_view().into_any()
    };

    let ib = ids_bu.clone();
    let guardar = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let Some(m) = elegido.get_untracked() else { return };
        if ocupado.get_untracked() {
            return;
        }
        let nombre = espacios(&nuevo.get_untracked());
        if nombre.is_empty() {
            return aviso_error("Escribí el nombre nuevo.");
        }
        if nombre == m.nombre {
            return aviso_error("Es el nombre que ya tiene.");
        }
        let otro = personas.with_untracked(|ps| ps.iter().find(|x| x.id != m.id && x.activo && norm_nombre(&x.nombre) == norm_nombre(&nombre)).cloned());
        let en_bu = ib.contains(&m.id);
        spawn_local(async move {
            if let Some(o) = otro {
                let msg = format!(
                    "Ya está {} {}. Con dos personas con el mismo nombre, los informes pueden quedar dudosos. ¿Cambiarlo igual?",
                    o.grado(),
                    o.nombre
                );
                if !confirmar("Nombre repetido", &msg, "Cambiar").await {
                    return;
                }
            }
            ocupado.try_set(true);
            let r = rpc_sin("cambiar_nombre", json!({ "p_persona": m.id, "p_nombre": nombre })).await;
            ocupado.try_set(false);
            match r {
                Ok(()) => {
                    let antes = m.nombre.clone();
                    // Igual que la base: los 2 últimos, el más nuevo primero.
                    personas.try_update(|ps| {
                        if let Some(x) = ps.iter_mut().find(|x| x.id == m.id && x.tropa == m.tropa) {
                            let mut a = vec![antes.clone()];
                            a.extend(x.nombres_anteriores.iter().filter(|y| **y != antes && **y != nombre).cloned());
                            a.truncate(2);
                            x.nombres_anteriores = a;
                            x.nombre = nombre.clone();
                        }
                    });
                    aviso(format!("{antes} ahora es {nombre}.{}", if en_bu { " También en Actividad BU." } else { "" }));
                    elegido.try_set(None);
                    texto.try_set(String::new());
                    nuevo.try_set(String::new());
                    let c = ultimos_cambios().await;
                    cambios.try_set(c);
                }
                Err(e) => fallo(&e),
            }
        });
    };

    view! {
        <div class="campo"><span>"Persona"</span>
            <div class="nom-combo">
                <input class="entrada" id="nom-buscar" node_ref=buscar_ref placeholder="Buscá por nombre o rango, o abrí la lista" autocomplete="off"
                    role="combobox" aria-expanded=move || abierto.get().to_string() aria-controls="nom-opciones" aria-label="Persona"
                    prop:value=move || texto.get()
                    on:focus=move |_| {
                        if let Some(i) = buscar_ref.get_untracked() { i.select(); }
                        abrir(texto_abrir());
                    }
                    on:click=move |_| if !abierto.get_untracked() { abrir(texto_abrir()); }
                    on:input=move |ev| {
                        let v = valor(&ev);
                        texto.set(v.clone());
                        elegido.set(None);
                        abrir(v);
                    }
                    on:blur=move |_| cerrar()
                    on:keydown=on_keydown/>
                <button type="button" id="nom-abrir" tabindex="-1" aria-label="Ver todos" on:mousedown=move |ev| {
                    ev.prevent_default();
                    if abierto.get_untracked() { return cerrar(); }
                    if let Some(i) = buscar_ref.get_untracked() { let _ = i.focus(); }
                    if !abierto.get_untracked() { abrir(String::new()); }
                }>"▾"</button>
                // mousedown: antes de que el buscador pierda el foco y se cierre la lista
                <div class="nom-opciones" id="nom-opciones" role="listbox" node_ref=ops_ref hidden=move || !abierto.get()
                    on:mousedown=|ev| ev.prevent_default()>{opciones}</div>
            </div>
        </div>
        {move || elegido.get().map(|m| {
            let et = etiqueta(&m);
            let r = rango(&m);
            let antes = (!m.nombres_anteriores.is_empty()).then(|| m.nombres_anteriores.join(", "));
            view! {
                <form id="nom-form" on:submit=guardar.clone()>
                    <label class="campo"><span>"Nombre nuevo"</span>
                        <input class="entrada" name="nombre" node_ref=nombre_ref maxlength="60" required autocomplete="off"
                            prop:value=move || nuevo.get() on:input=move |ev| nuevo.set(valor(&ev))/></label>
                    <div class="nom-vista"><span>{et}</span>" → "<strong id="nom-vista">{move || format!("{r} {}", espacios(&nuevo.get()))}</strong></div>
                    {antes.map(|a| view! { <p class="nom-antes">{format!("Nombres anteriores: {a}")}</p> })}
                    <div class="nom-pie">
                        <button type="button" class="btn" on:click=move |_| limpiar()>"Cancelar"</button>
                        <button class="btn primario" disabled=move || ocupado.get()>"Guardar"</button>
                    </div>
                </form>
            }
        })}
    }
}
