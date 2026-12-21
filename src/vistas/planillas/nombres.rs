//! Modal "Nombres" de la BU: agregar, editar o quitar a quién figura en la planilla del mes (`_plantel`).

use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::Value;

use super::datos::{self, COL_PLANTEL};
use super::{cargar, Ctx, GRADOS_TROPA};
use crate::api::R;
use crate::config::TipoCol;
use crate::modelos::Miembro;
use crate::ui::{abrir_modal, aviso, aviso_error, confirmar, fallo, valor};
use crate::util::{self, nombre_mes};

fn valor_plantel(m: &Miembro) -> String {
    format!("{}/{}", m.grado(), m.elite())
}

fn etiqueta(m: &Miembro) -> String {
    format!("{} {}", if m.grado().is_empty() { "—" } else { m.grado() }, m.nombre)
}

fn celda_plantel(ctx: Ctx, id: i64, v: Option<String>) -> Value {
    let mut c = datos::celda(ctx.p.id, ctx.anio.try_get_untracked().unwrap_or_default(), ctx.mes.try_get_untracked().unwrap_or(1), id, COL_PLANTEL);
    c.insert("valor".into(), v.map(Value::from).unwrap_or(Value::Null));
    Value::Object(c)
}

/// Si el mes muestra los nombres heredados de otro, antes de cambiar algo se guardan como propios de este mes.
async fn materializar(ctx: Ctx, excepto: Option<i64>) -> R<()> {
    let heredado = ctx.datos.try_with_untracked(|d| d.as_ref().and_then(|d| d.heredado)).flatten();
    if heredado.is_none() {
        return Ok(());
    }
    let lista: Vec<Value> =
        ctx.filas().iter().filter(|m| Some(m.id) != excepto).map(|m| celda_plantel(ctx, m.id, Some(valor_plantel(m)))).collect();
    datos::guardar_celdas(&lista).await?;
    ctx.datos.try_update(|d| {
        if let Some(d) = d {
            d.heredado = None;
        }
    });
    Ok(())
}

async fn agregar(ctx: Ctx, m: &Miembro) -> R<()> {
    materializar(ctx, None).await?;
    datos::guardar_celdas(&[celda_plantel(ctx, m.id, Some(valor_plantel(m)))]).await?;
    Ok(())
}

/// Quita a la persona del mes y borra sus números de ese mes.
async fn quitar(ctx: Ctx, m: &Miembro) -> R<()> {
    materializar(ctx, Some(m.id)).await?;
    let mut lista = vec![celda_plantel(ctx, m.id, None)];
    let (anio, mes) = (ctx.anio.try_get_untracked().unwrap_or_default(), ctx.mes.try_get_untracked().unwrap_or(1));
    for (i, c) in ctx.p.columnas.iter().enumerate() {
        if c.tipo != TipoCol::Calculada && ctx.reg_untracked(m.id, i).and_then(|r| r.valor).is_some() {
            let mut x = datos::celda(ctx.p.id, anio, mes, m.id, c.clave);
            x.insert("valor".into(), Value::Null);
            lista.push(Value::Object(x));
        }
    }
    // Todas las celdas de un upsert deben tener las mismas claves: van todas con "valor".
    datos::guardar_celdas(&lista).await?;
    Ok(())
}

pub(crate) fn abrir(ctx: Ctx) {
    let titulo = format!("Nombres · {} · {}", ctx.p.titulo, ctx.nombre_hoja());
    abrir_modal(titulo, "", move || view! { <Nombres ctx=ctx/> }.into_any());
}

#[component]
fn Nombres(ctx: Ctx) -> impl IntoView {
    let buscar = RwSignal::new(String::new());
    let nuevo_nombre = RwSignal::new(String::new());
    let nuevo_grado = RwSignal::new(GRADOS_TROPA[0].to_string());
    let editando = RwSignal::new(None::<i64>);
    let ed_nombre = RwSignal::new(String::new());
    let ed_grado = RwSignal::new(String::new());
    let ocupado = RwSignal::new(false);

    let hacer = move |f: std::pin::Pin<Box<dyn std::future::Future<Output = R<String>>>>| {
        ocupado.set(true);
        spawn_local(async move {
            match f.await {
                Ok(t) => {
                    if !t.is_empty() {
                        aviso(t);
                    }
                    cargar(ctx, true).await;
                }
                Err(e) => fallo(&e),
            }
            ocupado.try_set(false);
        });
    };

    let agregar_click = move || {
        let txt = buscar.get_untracked().trim().to_string();
        if txt.is_empty() {
            return;
        }
        let ids: Vec<i64> = ctx.filas().iter().map(|m| m.id).collect();
        let personas = ctx.datos.with_untracked(|d| d.as_ref().map(|d| d.personas.clone())).unwrap_or_default();
        let m = personas
            .iter()
            .find(|x| !ids.contains(&x.id) && etiqueta(x) == txt)
            .or_else(|| personas.iter().find(|x| !ids.contains(&x.id) && x.nombre.to_lowercase() == txt.to_lowercase()))
            .cloned();
        let Some(m) = m else {
            aviso_error("No encontré a nadie con ese nombre. Si es nuevo, crealo como tropa nueva.");
            return;
        };
        let hoja = ctx.nombre_hoja();
        hacer(Box::pin(async move {
            agregar(ctx, &m).await?;
            buscar.try_set(String::new());
            Ok(format!("{} agregado a {hoja}.", m.nombre))
        }));
    };

    let crear = move |e: ev::SubmitEvent| {
        e.prevent_default();
        let nombre = nuevo_nombre.get_untracked().trim().to_string();
        let grado = nuevo_grado.get_untracked();
        if nombre.is_empty() {
            return;
        }
        let hoja = ctx.nombre_hoja();
        let repetido = ctx
            .datos
            .with_untracked(|d| d.as_ref().map(|d| d.personas.iter().any(|x| x.nombre.to_lowercase() == nombre.to_lowercase())))
            .unwrap_or(false);
        hacer(Box::pin(async move {
            if repetido && !confirmar("Nombre repetido", &format!("Ya hay alguien llamado {nombre}. ¿Crear otra tropa igual?"), "Crear").await {
                return Ok(String::new());
            }
            let t = datos::crear_tropa(&nombre, &grado).await?;
            agregar(ctx, &t).await?;
            nuevo_nombre.try_set(String::new());
            nuevo_grado.try_set(GRADOS_TROPA[0].to_string());
            Ok(format!("{nombre} creado y agregado a {hoja}."))
        }));
    };

    let quitar_click = move |m: Miembro| {
        let hoja = ctx.nombre_hoja();
        let con_datos = ctx
            .p
            .columnas
            .iter()
            .enumerate()
            .any(|(i, c)| c.tipo != TipoCol::Calculada && ctx.reg_untracked(m.id, i).and_then(|r| r.valor).map(|v| !v.is_empty()).unwrap_or(false));
        hacer(Box::pin(async move {
            // Mejora: el original borraba los números del mes sin preguntar.
            if con_datos
                && !confirmar(
                    "Quitar de la planilla",
                    &format!("{} tiene datos cargados en {hoja}. Al quitarlo de la planilla se borran sus números de ese mes.", m.nombre),
                    "Quitar",
                )
                .await
            {
                return Ok(String::new());
            }
            quitar(ctx, &m).await?;
            Ok(format!("{} quitado de {hoja}.", m.nombre))
        }));
    };

    let guardar_tropa = move |m: Miembro| {
        let nombre = ed_nombre.get_untracked().trim().to_string();
        let grado = ed_grado.get_untracked();
        if nombre.is_empty() {
            return;
        }
        hacer(Box::pin(async move {
            datos::editar_tropa(m.id, &nombre, &grado).await?;
            let heredado = ctx.datos.try_with_untracked(|d| d.as_ref().and_then(|d| d.heredado)).flatten();
            if heredado.is_none() && ctx.filas().iter().any(|x| x.id == m.id) {
                datos::guardar_celdas(&[celda_plantel(ctx, m.id, Some(format!("{grado}/{}", m.elite())))]).await?;
            }
            editando.try_set(None);
            Ok("Tropa guardada.".to_string())
        }));
    };

    view! {
        <div id="nombres-aviso">
            {move || ctx.datos.with(|d| d.as_ref().and_then(|d| d.heredado)).map(|(a, m)| view! {
                <p class="ayuda" style="margin-top:0">
                    "Este mes todavía no tiene planilla propia: se muestran los nombres de "<strong>{format!("{} {a}", nombre_mes(m))}</strong>
                    {format!(". Con el primer cambio se guarda como la planilla de {}.", ctx.nombre_hoja())}
                </p>
            })}
        </div>
        <div class="nombres-agregar">
            <label class="campo" style="flex:1">
                <span>"Agregar a la planilla"</span>
                <input class="entrada" id="nombres-buscar" list="nombres-opciones" placeholder="Escribí el nombre…" autocomplete="off"
                    prop:value=move || buscar.get() on:input=move |e| buscar.set(valor(&e))
                    on:keydown={move |e: ev::KeyboardEvent| if e.key() == "Enter" { e.prevent_default(); agregar_click(); }}/>
            </label>
            <button class="btn primario" id="nombres-agregar" disabled=move || ocupado.get() on:click=move |_| agregar_click()>"Agregar"</button>
        </div>
        <datalist id="nombres-opciones">
            {move || {
                let ids: Vec<i64> = ctx.datos.with(|d| d.as_ref().map(|d| d.filas.iter().map(|m| m.id).collect()).unwrap_or_default());
                let personas = ctx.datos.with(|d| d.as_ref().map(|d| d.personas.clone())).unwrap_or_default();
                personas.iter().filter(|m| m.activo && !ids.contains(&m.id)).map(|m| view! { <option value=etiqueta(m)></option> }).collect_view()
            }}
        </datalist>
        <details class="nombres-nueva">
            <summary>"¿No está? Crear una tropa nueva"</summary>
            <form id="nombres-form-nueva" class="nombres-agregar" on:submit=crear>
                <label class="campo" style="flex:1">
                    <span>"Nombre"</span>
                    <input class="entrada" name="nombre" required maxlength="60" prop:value=move || nuevo_nombre.get() on:input=move |e| nuevo_nombre.set(valor(&e))/>
                </label>
                <label class="campo">
                    <span>"Rango"</span>
                    <select class="entrada" name="grado" prop:value=move || nuevo_grado.get() on:change=move |e| nuevo_grado.set(valor(&e))>
                        {GRADOS_TROPA.iter().map(|g| view! { <option value=*g>{*g}</option> }).collect_view()}
                    </select>
                </label>
                <button class="btn" disabled=move || ocupado.get()>"Crear y agregar"</button>
            </form>
            <p class="ayuda">"Los de Sargento para arriba y los élites se cargan en "<a href="#/miembros">"Miembros de la legión"</a>"."</p>
        </details>
        <div class="nombres-lista" id="nombres-lista">
            {move || {
                let filas = ctx.datos.with(|d| d.as_ref().map(|d| d.filas.clone())).unwrap_or_default();
                if filas.is_empty() {
                    return view! { <p class="vacio-chico">"Todavía no hay nombres en esta planilla."</p> }.into_any();
                }
                let personas = ctx.datos.with(|d| d.as_ref().map(|d| d.personas.clone())).unwrap_or_default();
                filas.iter().map(|m| {
                    let m = m.clone();
                    let id = m.id;
                    let m_q = m.clone();
                    // Edición en el lugar de una tropa.
                    let persona = personas.iter().find(|x| x.id == id).cloned().unwrap_or_else(|| m.clone());
                    view! {
                        <div class="nombres-fila" data-id=id>
                            {move || if editando.get() == Some(id) {
                                let p2 = persona.clone();
                                view! {
                                    <input class="entrada" maxlength="60" style="flex:1" prop:value=ed_nombre.get_untracked() on:input=move |e| ed_nombre.set(valor(&e))/>
                                    <select class="entrada" style="width:110px" prop:value=ed_grado.get_untracked() on:change=move |e| ed_grado.set(valor(&e))>
                                        {GRADOS_TROPA.iter().map(|g| view! { <option value=*g selected={util::norm_rango(g) == util::norm_rango(&ed_grado.get_untracked())}>{*g}</option> }).collect_view()}
                                    </select>
                                    <button class="btn chico primario" data-guardar-tropa disabled=move || ocupado.get() on:click=move |_| guardar_tropa(p2.clone())>"Guardar"</button>
                                }
                                .into_any()
                            } else {
                                let m = m.clone();
                                let m_q = m_q.clone();
                                let persona = persona.clone();
                                view! {
                                    <span class="nombres-quien">
                                        <b>{if m.grado().is_empty() { "—".to_string() } else { m.grado().to_string() }}</b>" "{m.nombre.clone()}" "
                                        <small class="tenue">{if m.tropa { "tropa" } else { "Legión" }}</small>
                                    </span>
                                    {if m.tropa {
                                        view! {
                                            <button class="btn-link" data-editar-tropa=id on:click=move |_| {
                                                ed_nombre.set(persona.nombre.clone());
                                                let g = GRADOS_TROPA.iter().find(|g| util::norm_rango(g) == util::norm_rango(persona.grado())).copied().unwrap_or(GRADOS_TROPA[0]);
                                                ed_grado.set(g.to_string());
                                                editando.set(Some(id));
                                            }>"Editar"</button>
                                        }
                                        .into_any()
                                    } else {
                                        view! { <a class="btn-link" href="#/miembros">"Editar en Miembros"</a> }.into_any()
                                    }}
                                    <button class="btn-link peligro" data-quitar-nombre=id disabled=move || ocupado.get() on:click=move |_| quitar_click(m_q.clone())>"Quitar"</button>
                                }
                                .into_any()
                            }}
                        </div>
                    }
                }).collect_view().into_any()
            }}
        </div>
    }
}
