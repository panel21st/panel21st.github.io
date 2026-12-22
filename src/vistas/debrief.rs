//! Herramienta de Debrief: arma el informe de debrief (el que reconoce la Herramienta de ascensos) para pegarlo en el canal
//! de felicitaciones. No guarda nada en la base: solo genera el texto, lo copia y lleva al canal. El borrador queda en este
//! navegador (`localStorage`).

use std::collections::HashMap;
use std::sync::Arc;

use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::{Deserialize, Serialize};

use crate::api;
use crate::config::{self, color_tipo_act};
use crate::enlaces;
use crate::estado::app;
use crate::modelos::{ordenar_miembros, Miembro};
use crate::ui::fecha::SelectorFecha;
use crate::ui::{aviso, aviso_error, confirmar, fallo, valor, Vacio};
use crate::util::{self, indice_rango, plural};

use super::actividad::{copiar_texto, mencion};

const CLAVE_DEBRIEF: &str = "bd21_debrief_v1";
const RAMAS: [(&str, &str); 3] = [("asalto", "Asalto"), ("apoyo", "Apoyo"), ("recon", "Reconocimiento")];
const SEPARADOR: &str = "━━━━━━━━";

#[derive(Clone, Copy)]
struct TipoDeb {
    id: &'static str,
    nombre: &'static str,
    /// Pide la rama (Capacitación élite).
    rama: bool,
    /// Sin responsables (Misión).
    sin_resp: bool,
}
const fn td(id: &'static str, nombre: &'static str, rama: bool, sin_resp: bool) -> TipoDeb {
    TipoDeb { id, nombre, rama, sin_resp }
}
/// Los mismos títulos que detecta la Herramienta de ascensos (las trys no suman en ascensos).
const TIPOS: [TipoDeb; 6] = [
    td("ent_21", "Entrenamiento 21st", false, false),
    td("ent_esp", "Capacitación élite", true, false),
    td("ent_bu", "Entrenamiento BU", false, false),
    td("rol_pj", "Rol de PJ", false, false),
    td("mision", "Misión", false, true),
    td("minirol", "Minirol", false, false),
];

fn tipo_deb(id: &str) -> TipoDeb {
    TIPOS.iter().copied().find(|t| t.id == id).unwrap_or(TIPOS[0])
}

fn titulo(id: &str, rama: &str) -> String {
    match id {
        "ent_esp" => format!("REGISTRO DE CAPACITACIÓN {}", RAMAS.iter().find(|r| r.0 == rama).map(|r| r.1).unwrap_or("").to_uppercase()),
        "ent_bu" => "REGISTRO DE ENTRENAMIENTO BU".into(),
        "rol_pj" => "REGISTRO DE OPERATIVO".into(),
        "mision" => "REGISTRO DE MISIÓN".into(),
        "minirol" => "REGISTRO DE MINIROL".into(),
        _ => "REGISTRO DE ENTRENAMIENTO".into(),
    }
}

/// Renglón limpio: sin viñetas al inicio, sin `< >` envolventes y con los espacios colapsados.
fn limpiar_renglon(t: &str) -> String {
    let mut s = t.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '–' | '•' | '*'));
    if let Some(r) = s.strip_prefix('<') {
        s = r.trim_start();
    }
    let s = match s.strip_suffix('>') {
        Some(r) => r.trim_end(),
        None => s,
    };
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn renglones(txt: &str) -> Vec<String> {
    txt.split('\n').map(|l| limpiar_renglon(l.strip_suffix('\r').unwrap_or(l))).filter(|l| !l.is_empty()).collect()
}

/// Rango del renglón "RANGO Nombre": el mayor prefijo de 3, 2 o 1 palabras que sea un rango conocido (-1 si no hay).
fn rango_de_renglon(t: &str) -> i64 {
    let partes: Vec<&str> = t.split_whitespace().collect();
    let max = 3.min(partes.len().saturating_sub(1));
    (1..=max).rev().find_map(|n| indice_rango(&partes[..n].join(" "))).map(|i| i as i64).unwrap_or(-1)
}

fn lista(txt: &str) -> String {
    let r = renglones(txt);
    if r.is_empty() {
        "- Ninguna.".into()
    } else {
        r.iter().map(|x| format!("- {x}")).collect::<Vec<_>>().join("\n")
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Borrador {
    tipo: String,
    resp: Option<Vec<i64>>,
    rama: String,
    lugar: String,
    fecha: String,
    felic: String,
    obs: String,
    part: String,
}

fn leer_borrador() -> Borrador {
    util::storage_get(CLAVE_DEBRIEF).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn borrar_borrador() {
    if let Some(s) = util::window().local_storage().ok().flatten() {
        let _ = s.remove_item(CLAVE_DEBRIEF);
    }
}

#[component]
pub fn Debrief() -> impl IntoView {
    let datos: RwSignal<Option<Result<Arc<Vec<Miembro>>, String>>> = RwSignal::new(None);
    // "Empezar de nuevo" vuelve a crear el formulario.
    let ronda = RwSignal::new(0u32);
    spawn_local(async move {
        let r = api::listar_miembros().await;
        if let Err(e) = &r {
            fallo(e);
        }
        datos.try_set(Some(r.map(Arc::new).map_err(|e| e.mensaje)));
    });
    move || match datos.get() {
        None => view! { <Vacio texto="Cargando…"/> }.into_any(),
        Some(Err(m)) => view! { <Vacio texto=format!("No se pudo cargar: {m}")/> }.into_any(),
        Some(Ok(miembros)) => {
            ronda.track();
            view! { <FormDebrief miembros=miembros ronda=ronda/> }.into_any()
        }
    }
}

#[component]
fn FormDebrief(miembros: Arc<Vec<Miembro>>, ronda: RwSignal<u32>) -> impl IntoView {
    let por_id: Arc<HashMap<i64, Miembro>> = Arc::new(miembros.iter().map(|m| (m.id, m.clone())).collect());
    let yo = app().mi_miembro_id().filter(|id| por_id.contains_key(id));
    let mut activos: Vec<Miembro> = miembros.iter().filter(|m| m.activo).cloned().collect();
    ordenar_miembros(&mut activos);
    let activos = Arc::new(activos);
    let etiqueta = |m: &Miembro| m.nombre_completo();

    let b = leer_borrador();
    let tipo = RwSignal::new(if TIPOS.iter().any(|t| t.id == b.tipo) { b.tipo.clone() } else { "ent_21".to_string() });
    let resp = RwSignal::new(b.resp.clone().unwrap_or_else(|| yo.into_iter().collect()).into_iter().filter(|id| por_id.contains_key(id)).collect::<Vec<i64>>());
    let rama = RwSignal::new(b.rama.clone());
    let lugar = RwSignal::new(b.lugar.clone());
    let hoy = util::iso(util::hoy());
    let fecha = RwSignal::new(if b.fecha.is_empty() { hoy.clone() } else { b.fecha.clone() });
    let felic = RwSignal::new(b.felic.clone());
    let obs = RwSignal::new(b.obs.clone());
    let part = RwSignal::new(b.part.clone());
    let buscar = RwSignal::new(String::new());
    let salida: RwSignal<Option<String>> = RwSignal::new(None);
    let ta = NodeRef::<leptos::html::Textarea>::new();

    // Se guarda el borrador en cada cambio; cualquier cambio deja la salida desactualizada.
    Effect::new(move |_| {
        let bo = Borrador {
            tipo: tipo.get(),
            resp: Some(resp.get()),
            rama: rama.get(),
            lugar: lugar.get(),
            fecha: fecha.get(),
            felic: felic.get(),
            obs: obs.get(),
            part: part.get(),
        };
        if let Ok(t) = serde_json::to_string(&bo) {
            util::storage_set(CLAVE_DEBRIEF, &t);
        }
        salida.set(None);
    });

    let botones = TIPOS
        .iter()
        .map(|t| {
            let id = t.id;
            view! {
                <button type="button" role="radio" data-tipo=id style=format!("--c:{}", color_tipo_act(id))
                    aria-checked=move || (tipo.get() == id).to_string() class:activo=move || tipo.get() == id
                    on:click=move |_| tipo.set(id.to_string())>
                    <i></i>{t.nombre}
                </button>
            }
        })
        .collect_view();

    let agregar = {
        let activos = activos.clone();
        move || {
            let v = buscar.get_untracked().trim().to_lowercase();
            if v.is_empty() {
                return;
            }
            let m = activos
                .iter()
                .find(|x| etiqueta(x).to_lowercase() == v)
                .or_else(|| activos.iter().find(|x| etiqueta(x).to_lowercase().contains(&v)));
            let Some(m) = m else {
                aviso_error("No encontré a ese miembro.");
                return;
            };
            let id = m.id;
            resp.update(|r| {
                if !r.contains(&id) {
                    r.push(id);
                }
            });
            buscar.set(String::new());
        }
    };
    let agregar2 = agregar.clone();
    let chips = {
        let por_id = por_id.clone();
        move || {
            resp.get()
                .into_iter()
                .map(|id| {
                    let t = por_id.get(&id).map(etiqueta).unwrap_or_else(|| format!("#{id}"));
                    view! {
                        <span class="chip-acomp">{t}<button type="button" aria-label="Quitar" on:click=move |_| resp.update(|r| r.retain(|x| *x != id))>"×"</button></span>
                    }
                })
                .collect_view()
        }
    };
    let opciones = activos.iter().map(|m| view! { <option value=etiqueta(m)></option> }).collect_view();

    let ordenar = move |_| {
        let mut l: Vec<(String, i64)> = renglones(&part.get_untracked()).into_iter().map(|t| { let r = rango_de_renglon(&t); (t, r) }).collect();
        // Mayor rango arriba; sin rango reconocido, al final (orden estable).
        l.sort_by(|a, c| c.1.cmp(&a.1));
        part.set(l.iter().map(|(t, _)| format!("<{t}>")).collect::<Vec<_>>().join("\n"));
        let sin = l.iter().filter(|x| x.1 < 0).count() as i64;
        if sin > 0 {
            aviso(format!("Ordenado. {} al final porque no reconocí el rango.", plural(sin, "renglón quedó", "renglones quedaron")));
        } else {
            aviso("Participantes ordenados por rango.");
        }
    };

    let limpiar = move |_| {
        spawn_local(async move {
            if !confirmar("Empezar de nuevo", "Se borra todo lo que cargaste en el debrief.", "Borrar").await {
                return;
            }
            borrar_borrador();
            ronda.try_update(|v| *v += 1);
        });
    };

    let texto = {
        let por_id = por_id.clone();
        move || -> String {
            let t = tipo_deb(&tipo.get_untracked());
            let f = fecha.get_untracked();
            let p: Vec<&str> = f.split('-').collect();
            let (a, m, d) = (p.first().copied().unwrap_or(""), p.get(1).copied().unwrap_or(""), p.get(2).copied().unwrap_or(""));
            let lugar_txt = lugar.get_untracked().split_whitespace().collect::<Vec<_>>().join(" ").to_uppercase();
            let mut l = vec!["```prolog".to_string(), format!("{} [{lugar_txt} | {d}/{m}/{a}]", titulo(t.id, &rama.get_untracked())), "```".into()];
            if !t.sin_resp {
                let menciones = resp.get_untracked().iter().filter_map(|id| por_id.get(id)).map(mencion).collect::<Vec<_>>().join(" ");
                l.push(format!("**__Responsables:__** {menciones}"));
            }
            l.extend([
                "**__Informe:__** ".to_string(),
                String::new(),
                format!("{SEPARADOR} Felicitaciones {SEPARADOR}"),
                String::new(),
                lista(&felic.get_untracked()),
                String::new(),
                format!("{SEPARADOR} Observaciones {SEPARADOR}"),
                String::new(),
                lista(&obs.get_untracked()),
                String::new(),
                "```md".into(),
                format!("{SEPARADOR} PARTICIPANTES {SEPARADOR}"),
            ]);
            l.extend(renglones(&part.get_untracked()).into_iter().map(|x| format!("<{x}>")));
            l.push("```".into());
            l.push(match enlaces::canal("faltantes") {
                Some(c) => format!("Si falta alguno me taguean en {c}"),
                None => "Si falta alguno me taguean".to_string(),
            });
            l.join("\n")
        }
    };

    let generar = move |e: ev::SubmitEvent| {
        e.prevent_default();
        let t = tipo_deb(&tipo.get_untracked());
        let falta = if t.rama && rama.get_untracked().is_empty() {
            "Elegí la rama."
        } else if lugar.get_untracked().trim().is_empty() {
            "Poné el lugar."
        } else if fecha.get_untracked().is_empty() {
            "Poné la fecha."
        } else if !t.sin_resp && resp.with_untracked(|r| r.is_empty()) {
            "Agregá al menos un responsable."
        } else if renglones(&part.get_untracked()).is_empty() {
            "Poné los participantes."
        } else {
            ""
        };
        if !falta.is_empty() {
            aviso_error(falta);
            return;
        }
        let txt = texto();
        salida.set(Some(txt.clone()));
        spawn_local(async move {
            if copiar_texto(&txt).await {
                aviso(if untrack(|| enlaces::canal("debrief")).is_some() {
                    "Informe copiado. Tocá \"Ir al canal de felicitaciones\" y pegalo con Ctrl+V."
                } else {
                    "Informe copiado. Pegalo en el canal de felicitaciones con Ctrl+V."
                });
            } else {
                gloo_timers::future::TimeoutFuture::new(0).await;
                if let Some(t) = ta.try_get_untracked().flatten() {
                    t.select();
                }
                aviso_error("No se pudo copiar solo: copiá el texto de abajo (Ctrl+C).");
            }
        });
    };

    let icono = config::svg_icono("debrief", "✎");
    view! {
        <div class="formu-pagina"><section class="tarjeta formu-tarjeta">
            <header class="nom-cabecera"><span class="nom-icono" inner_html=icono></span>
                <div><h2>"Herramienta de Debrief"</h2><p>"Armá el informe, copialo y pegalo en el canal de felicitaciones. No se guarda en la web."</p></div></header>
            <form id="form-deb" on:submit=generar>
                <div class="campo"><span>"¿Qué actividad fue?"</span>
                    <div class="tipos-act" id="deb-tipos" role="radiogroup" aria-label="Tipo de actividad">{botones}</div></div>
                <label class="campo" id="deb-campo-rama" hidden=move || !tipo_deb(&tipo.get()).rama><span>"Rama"</span>
                    <select name="rama" on:change=move |e| rama.set(valor(&e))>
                        <option value="" prop:selected=move || rama.with(|r| r.is_empty())>"— Elegir —"</option>
                        {RAMAS.iter().map(|&(k, n)| view! { <option value=k prop:selected=move || rama.with(|r| r == k)>{n}</option> }).collect_view()}
                    </select></label>
                <div class="fila-campos">
                    <label class="campo"><span>"Lugar"</span>
                        <input name="lugar" maxlength="80" autocomplete="off" prop:value=move || lugar.get() on:input=move |e| lugar.set(valor(&e))/></label>
                    <div class="campo"><span>"Fecha"</span><SelectorFecha valor=fecha max=Some(hoy)/></div>
                </div>
                <div class="campo" id="deb-campo-resp" hidden=move || tipo_deb(&tipo.get()).sin_resp>
                    <span>"Responsables "<small class="tenue">"(entrenadores o realizadores; van con tag de Discord)"</small></span>
                    <div class="deb-resp"><span id="deb-chips" class="deb-chips">{chips}</span>
                        <input id="deb-buscar" class="entrada" list="deb-miembros" placeholder="Agregar responsable…" autocomplete="off"
                            prop:value=move || buscar.get() on:input=move |e| buscar.set(valor(&e))
                            on:change=move |_| agregar()
                            on:keydown=move |e: ev::KeyboardEvent| if e.key() == "Enter" { e.prevent_default(); agregar2(); }/>
                        <datalist id="deb-miembros">{opciones}</datalist></div></div>
                <label class="campo"><span>"Felicitaciones "<small class="tenue">"(una por renglón; vacío = Ninguna)"</small></span>
                    <textarea name="felic" rows="3" maxlength="3000" prop:value=move || felic.get() on:input=move |e| felic.set(valor(&e))></textarea></label>
                <label class="campo"><span>"Observaciones "<small class="tenue">"(una por renglón; vacío = Ninguna)"</small></span>
                    <textarea name="obs" rows="3" maxlength="3000" prop:value=move || obs.get() on:input=move |e| obs.set(valor(&e))></textarea></label>
                <div class="campo"><span class="deb-cab-part">"Participantes "<small class="tenue">"(uno por renglón: rango y nombre)"</small>" "
                        <button type="button" class="btn chico" id="deb-ordenar" on:click=ordenar>"Ordenar por rango"</button></span>
                    <textarea name="part" rows="8" maxlength="5000" class="mono" prop:value=move || part.get() on:input=move |e| part.set(valor(&e))></textarea></div>
                <div class="deb-acciones">
                    <button type="submit" class="btn primario">"Generar y copiar informe"</button>
                    <a class="btn primario" id="deb-canal" href=move || enlaces::canal("debrief") target="_blank" rel="noopener" hidden=move || salida.with(|s| s.is_none()) || enlaces::canal("debrief").is_none()>"Ir al canal de felicitaciones"</a>
                    <button type="button" class="btn" id="deb-limpiar" on:click=limpiar>"Empezar de nuevo"</button>
                </div>
                <textarea id="deb-salida" class="mono" rows="14" readonly aria-label="Informe generado" node_ref=ta
                    hidden=move || salida.with(|s| s.is_none()) prop:value=move || salida.get().unwrap_or_default()></textarea>
            </form>
        </section></div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn renglon() {
        assert_eq!(limpiar_renglon("  - <SGT  Pepe>"), "SGT Pepe");
        assert_eq!(rango_de_renglon("CMD B Fulano"), indice_rango("CMD B").unwrap() as i64);
        assert_eq!(rango_de_renglon("Fulano"), -1);
    }
}
