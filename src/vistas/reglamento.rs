//! Reglamento: normas de la legión y del calendario, en secciones ordenadas (tabla `reglamento`, datos = {titulo, texto}).
//!
//! Mejoras respecto del original:
//! - Reordenar: se calcula el orden final completo y se renumeran (1..n) solo las secciones que cambian, así nunca
//!   quedan dos con el mismo `orden` ni choca con una tercera; si falla a mitad de camino se vuelve a leer de la base.
//! - Una edición que la base rechaza en silencio (RLS sin filas) avisa "No tenés permiso".
//! - El texto se arma siempre escapado (nunca HTML del usuario).

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::{Deserialize, Serialize};
use serde_json::json;
use wasm_bindgen::JsCast;

#[allow(unused_imports)]
use crate::estado::Ruta;
use crate::estado::app;
use crate::sb::rest::de;
use crate::sb::Error;
use crate::ui::{abrir_modal, aviso, aviso_error, cerrar_modal_id, confirmar, fallo, hay_modal, valor, Vacio};
use crate::util::esc;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct DatosSeccion {
    titulo: String,
    texto: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Seccion {
    id: i64,
    orden: i64,
    datos: DatosSeccion,
    bloqueado: bool,
    creado_en: String,
}

impl Seccion {
    fn titulo(&self) -> String {
        if self.datos.titulo.trim().is_empty() {
            "Sin título".into()
        } else {
            self.datos.titulo.clone()
        }
    }
}

async fn listar() -> Result<Vec<Seccion>, Error> {
    de("reglamento").select("*").order("orden", true).order("id", true).todos().await
}

fn ordenar(l: &mut [Seccion]) {
    l.sort_by(|a, b| a.orden.cmp(&b.orden).then(a.id.cmp(&b.id)));
}

/// Update de una sección; sin filas = la base no lo dejó.
async fn actualizar(id: i64, cuerpo: serde_json::Value) -> Result<Seccion, Error> {
    let mut v: Vec<Seccion> = de("reglamento").eq("id", id).update(&cuerpo).await?;
    v.pop().ok_or_else(|| Error::nuevo("No tenés permiso para hacer esto."))
}

// ------------------------------------------------------------------ formato del texto

/// "Puntualidad: respetar…" → la etiqueta en negrita.
fn con_etiqueta(t: &str) -> String {
    if let Some((et, resto)) = t.split_once(':') {
        let n = et.chars().count();
        if (2..=40).contains(&n) && resto.starts_with(char::is_whitespace) {
            return format!("<strong>{}:</strong> {}", esc(et), esc(resto.trim_start()));
        }
    }
    esc(t)
}

/// `^\s*[•\-–]\s+(.*)`
fn vineta(l: &str) -> Option<&str> {
    let t = l.trim_start();
    let mut cs = t.chars();
    let c = cs.next()?;
    if !matches!(c, '•' | '-' | '–') {
        return None;
    }
    let resto = cs.as_str();
    if !resto.starts_with(char::is_whitespace) {
        return None;
    }
    Some(resto.trim_start())
}

/// `^(Ejemplo|Importante|Metas grupales)\s*:\s*(.*)$` sin distinguir mayúsculas.
fn nota(l: &str) -> Option<(&str, &str)> {
    let t = l.trim();
    for k in ["Ejemplo", "Importante", "Metas grupales"] {
        if t.len() >= k.len() && t.is_char_boundary(k.len()) && t[..k.len()].eq_ignore_ascii_case(k) {
            let resto = t[k.len()..].trim_start();
            if let Some(r) = resto.strip_prefix(':') {
                return Some((&t[..k.len()], r.trim_start()));
            }
        }
    }
    None
}

/// Texto con formato simple: viñetas con "•"/"-", notas, bloques ``` como código. Todo escapado.
fn formatear(texto: &str) -> String {
    let mut html = String::new();
    let (mut lista, mut codigo) = (false, false);
    for l in texto.split('\n') {
        let l = l.strip_suffix('\r').unwrap_or(l);
        if l.trim().starts_with("```") {
            if lista {
                html.push_str("</ul>");
                lista = false;
            }
            html.push_str(if codigo { "</pre>" } else { "<pre class=\"bloque-codigo\">" });
            codigo = !codigo;
            continue;
        }
        if codigo {
            html.push_str(&esc(l));
            html.push('\n');
            continue;
        }
        if let Some(v) = vineta(l) {
            if !lista {
                html.push_str("<ul>");
                lista = true;
            }
            html.push_str(&format!("<li>{}</li>", con_etiqueta(v)));
            continue;
        }
        if lista {
            html.push_str("</ul>");
            lista = false;
        }
        if l.trim().is_empty() {
            continue;
        }
        match nota(l) {
            Some((k, r)) => html.push_str(&format!("<p class=\"regl-nota\"><strong>{}:</strong> {}</p>", esc(k), esc(r))),
            None => html.push_str(&format!("<p>{}</p>", esc(l))),
        }
    }
    if lista {
        html.push_str("</ul>");
    }
    if codigo {
        html.push_str("</pre>");
    }
    html
}

fn desplazar(el: &web_sys::Element) {
    let op = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&op, &"behavior".into(), &"smooth".into());
    let _ = js_sys::Reflect::set(&op, &"block".into(), &"start".into());
    if let Ok(f) = js_sys::Reflect::get(el, &"scrollIntoView".into()) {
        if let Ok(f) = f.dyn_into::<js_sys::Function>() {
            let _ = f.call1(el, &op);
        }
    }
}

// ------------------------------------------------------------------ vista

#[component]
pub fn Reglamento() -> impl IntoView {
    let editable = app().puede_editar_seccion("reglamento");
    let secciones = RwSignal::new(Vec::<Seccion>::new());
    let cargado = RwSignal::new(false);
    let ocupado = RwSignal::new(false);

    let recargar = move || {
        spawn_local(async move {
            match listar().await {
                Ok(l) => {
                    secciones.try_set(l);
                    cargado.try_set(true);
                }
                Err(e) => fallo(&e),
            }
        });
    };
    recargar();
    crate::sb::realtime::suscribir_vista(&["reglamento"], move || {
        if !hay_modal() && !ocupado.get_untracked() {
            recargar();
        }
    });

    // Intercambia con la vecina: se renumera todo el orden (1..n) y se guardan solo las que cambian.
    let mover = move |id: i64, dir: i64| {
        if ocupado.get_untracked() {
            return;
        }
        let mut l = secciones.get_untracked();
        let Some(i) = l.iter().position(|s| s.id == id) else { return };
        let j = i as i64 + dir;
        if j < 0 || j as usize >= l.len() {
            return;
        }
        l.swap(i, j as usize);
        let cambios: Vec<(i64, i64)> =
            l.iter().enumerate().filter(|(k, s)| s.orden != *k as i64 + 1).map(|(k, s)| (s.id, k as i64 + 1)).collect();
        for (k, s) in l.iter_mut().enumerate() {
            s.orden = k as i64 + 1;
        }
        ocupado.set(true);
        spawn_local(async move {
            let mut error = None;
            for (id, orden) in cambios {
                if let Err(e) = actualizar(id, json!({ "orden": orden })).await {
                    error = Some(e);
                    break;
                }
            }
            match error {
                None => {
                    secciones.try_set(l);
                }
                Some(e) => {
                    fallo(&e);
                    if let Ok(l) = listar().await {
                        secciones.try_set(l);
                    }
                }
            }
            ocupado.try_set(false);
        });
    };

    let alternar_bloqueo = move |id: i64| {
        let Some(s) = secciones.with_untracked(|l| l.iter().find(|s| s.id == id).cloned()) else { return };
        spawn_local(async move {
            match actualizar(s.id, json!({ "bloqueado": !s.bloqueado })).await {
                Ok(g) => {
                    secciones.try_update(|l| {
                        if let Some(x) = l.iter_mut().find(|x| x.id == g.id) {
                            *x = g;
                        }
                    });
                }
                Err(e) => fallo(&e),
            }
        });
    };

    let borrar = move |id: i64| {
        let Some(s) = secciones.with_untracked(|l| l.iter().find(|s| s.id == id).cloned()) else { return };
        spawn_local(async move {
            if !confirmar("Borrar sección", &format!("¿Borrar la sección \"{}\"?", s.datos.titulo), "Borrar").await {
                return;
            }
            match de("reglamento").eq("id", s.id).delete().await {
                Ok(()) => {
                    secciones.try_update(|l| l.retain(|x| x.id != s.id));
                }
                Err(e) => fallo(&e),
            }
        });
    };

    let indice = move || {
        secciones
            .get()
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                let id = s.id;
                view! {
                    <a href="#" on:click=move |ev| {
                        ev.prevent_default();
                        if let Some(el) = crate::util::window().document().and_then(|d| d.get_element_by_id(&format!("regl-{id}"))) {
                            desplazar(&el);
                        }
                    }><span class="regl-n">{i + 1}</span>{s.titulo()}</a>
                }
            })
            .collect_view()
    };

    let lista = move || {
        let l = secciones.get();
        if !cargado.get() {
            return view! { <Vacio texto="Cargando…"/> }.into_any();
        }
        if l.is_empty() {
            return view! { <div class="vacio">"Todavía no hay secciones en el reglamento."</div> }.into_any();
        }
        let n = l.len();
        l.into_iter()
            .enumerate()
            .map(|(i, s)| {
                let id = s.id;
                let bloq = s.bloqueado;
                let s2 = s.clone();
                let acciones = editable.then(move || {
                    view! {
                        <div class="regl-acciones">
                            <button class="btn chico" title="Subir" disabled=i == 0 on:click=move |_| mover(id, -1)>"↑"</button>
                            <button class="btn chico" title="Bajar" disabled=i + 1 == n on:click=move |_| mover(id, 1)>"↓"</button>
                            <button class="btn chico" title=if bloq { "Desbloquear" } else { "Bloquear" } on:click=move |_| alternar_bloqueo(id)>
                                {if bloq { "🔓" } else { "🔒" }}
                            </button>
                            <button class="btn chico" disabled=bloq on:click=move |_| editar(Some(s2.clone()), secciones)>"Editar"</button>
                            <button class="btn chico peligro" title="Borrar" disabled=bloq on:click=move |_| borrar(id)>"✕"</button>
                        </div>
                    }
                });
                view! {
                    <section class="tarjeta seccion-reglamento" class:bloqueada=bloq id=format!("regl-{id}")>
                        <header>
                            <h3>
                                <span class="regl-n">{i + 1}</span>{s.titulo()}
                                {bloq.then(|| view! { " "<span class="regl-candado" title="Bloqueada">"🔒"</span> })}
                            </h3>
                            {acciones}
                        </header>
                        <div class="texto-reglamento" inner_html=formatear(&s.datos.texto)></div>
                    </section>
                }
            })
            .collect_view()
            .into_any()
    };

    view! {
        <div class="regl-layout">
            <aside class="regl-indice tarjeta">
                <h3>"Secciones"</h3>
                <nav id="regl-indice">{indice}</nav>
                <a class="link-suave regl-cal" href="#/calendario">"Ir al calendario →"</a>
                {editable.then(|| view! {
                    <button class="btn chico" id="btn-seccion" on:click=move |_| editar(None, secciones)>"+ Agregar sección"</button>
                    <p class="ayuda" style="margin:0">"Las secciones con 🔒 no se pueden editar ni borrar hasta desbloquearlas."</p>
                })}
            </aside>
            <div id="lista-reglamento" class="reglamento">{lista}</div>
        </div>
    }
}

fn editar(s: Option<Seccion>, secciones: RwSignal<Vec<Seccion>>) {
    let titulo_modal = if s.is_some() { "Editar sección" } else { "Nueva sección" };
    let mid = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let m2 = mid.clone();
    let id = abrir_modal(titulo_modal, "", move || view! { <FormSeccion s=s.clone() secciones=secciones mid=m2.clone()/> }.into_any());
    mid.store(id, std::sync::atomic::Ordering::Relaxed);
}

#[component]
fn FormSeccion(s: Option<Seccion>, secciones: RwSignal<Vec<Seccion>>, mid: std::sync::Arc<std::sync::atomic::AtomicU64>) -> impl IntoView {
    let titulo = RwSignal::new(s.as_ref().map(|s| s.datos.titulo.clone()).unwrap_or_default());
    let texto = RwSignal::new(s.as_ref().map(|s| s.datos.texto.clone()).unwrap_or_default());
    let guardando = RwSignal::new(false);
    let id_sec = s.as_ref().map(|s| s.id);
    let cerrar = {
        let mid = mid.clone();
        move || cerrar_modal_id(mid.load(std::sync::atomic::Ordering::Relaxed))
    };
    let cerrar2 = cerrar.clone();
    let enviar = move |ev: web_sys::SubmitEvent| {
        ev.prevent_default();
        if guardando.get_untracked() {
            return;
        }
        let t = titulo.get_untracked().trim().to_string();
        if t.is_empty() {
            aviso_error("Poné el título.");
            return;
        }
        let datos = json!({ "titulo": t, "texto": texto.get_untracked().trim_end() });
        let cerrar = cerrar2.clone();
        guardando.set(true);
        spawn_local(async move {
            let r: Result<Seccion, Error> = match id_sec {
                Some(id) => actualizar(id, json!({ "datos": datos })).await,
                None => {
                    let orden = secciones.with_untracked(|l| l.last().map(|x| x.orden).unwrap_or(0)) + 1;
                    let v: Result<Vec<Seccion>, Error> = de("reglamento").insert(&json!({ "orden": orden, "datos": datos, "bloqueado": false })).await;
                    v.and_then(|mut v| v.pop().ok_or_else(|| Error::nuevo("No tenés permiso para hacer esto.")))
                }
            };
            match r {
                Ok(g) => {
                    secciones.try_update(|l| {
                        match l.iter_mut().find(|x| x.id == g.id) {
                            Some(x) => *x = g,
                            None => l.push(g),
                        }
                        ordenar(l);
                    });
                    cerrar();
                    aviso("Sección guardada.");
                }
                Err(e) => {
                    fallo(&e);
                    guardando.try_set(false);
                }
            }
        });
    };
    view! {
        <form id="form-seccion" on:submit=enviar>
            <label class="campo"><span>"Título"</span>
                <input name="titulo" required maxlength="120" prop:value=move || titulo.get() on:input=move |ev| titulo.set(valor(&ev))/>
            </label>
            <label class="campo"><span>"Texto"</span>
                <textarea name="texto" rows="12" style="min-height:240px" prop:value=move || texto.get() on:input=move |ev| texto.set(valor(&ev))></textarea>
            </label>
            <p class="ayuda" style="margin:-6px 0 12px">"Empezá una línea con \"• \" para hacer una viñeta. Encerrá un ejemplo entre líneas con ``` para mostrarlo como formato."</p>
            <div class="modal-pie">
                <button type="button" class="btn" on:click=move |_| cerrar()>"Cancelar"</button>
                <button class="btn primario" disabled=move || guardando.get()>"Guardar"</button>
            </div>
        </form>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formato() {
        assert_eq!(formatear("• Puntualidad: llegar a horario"), "<ul><li><strong>Puntualidad:</strong> llegar a horario</li></ul>");
        assert_eq!(formatear("Hola <b>\n\nimportante: ojo"), "<p>Hola &lt;b&gt;</p><p class=\"regl-nota\"><strong>importante:</strong> ojo</p>");
        assert_eq!(formatear("```\n<x>\n```"), "<pre class=\"bloque-codigo\">&lt;x&gt;\n</pre>");
        assert_eq!(formatear("- a\n- b\nfin"), "<ul><li>a</li><li>b</li></ul><p>fin</p>");
    }
}
