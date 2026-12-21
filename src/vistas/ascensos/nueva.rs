//! Pestaña "Nueva revisión": se pegan los informes uno por uno (borrador local) y al final se guarda la revisión.
//!
//! Mejoras: el borrador local es de cada cuenta (antes lo compartían todas las cuentas del navegador, 10.1.19); cada
//! informe se lee una sola vez y no en cada repintado (10.3.4).

use std::collections::HashMap;
use std::sync::Arc;

use chrono::Datelike;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::bu::{identificar, ids_bu_del_mes, plantel_bu, FilaPlantel, Indice};
use super::comun::{resumen, tabla_ascenso, ver_informes, Datos, OrdenAsc, Revision};
use super::lector::{
    actividad, es_link_valido, fecha_informe, leer_informe, lugar_fecha, nombre_actividad, nombre_col_bu, rangos_de_grupos, rangos_grupo, recontar,
    texto_grupos, tipo, visible, InformeAsc, Leido, ACTIVIDADES, GRUPOS,
};
use crate::estado::app;
use crate::sb::rest::de;
use crate::ui::{aviso, aviso_error, confirmar, fallo, tildado, valor};
use crate::util::{fecha_corta, hoy, ir_a, nombre_mes, norm_rango, storage_get, storage_set};

const CLAVE_VIEJA: &str = "bd21_ascensos_v2";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Borrador {
    cuenta: Vec<String>,
    informes: Vec<InformeAsc>,
    #[serde(rename = "tituloRev", skip_serializing_if = "Option::is_none")]
    titulo_rev: Option<String>,
}

fn clave() -> String {
    format!("{CLAVE_VIEJA}:{}", app().mi_perfil_id())
}

fn leer_borrador() -> Borrador {
    let mut b = storage_get(&clave()).and_then(|t| serde_json::from_str::<Borrador>(&t).ok());
    if b.is_none() {
        // Borrador guardado por la versión anterior (uno solo por navegador): pasa a esta cuenta.
        b = storage_get(CLAVE_VIEJA).and_then(|t| serde_json::from_str::<Borrador>(&t).ok());
        if b.is_some() {
            if let Some(s) = crate::util::window().local_storage().ok().flatten() {
                let _ = s.remove_item(CLAVE_VIEJA);
            }
        }
    }
    let mut b = b.unwrap_or_default();
    if b.cuenta.is_empty() {
        b.cuenta = vec!["soldados".into()];
    }
    b
}

fn guardar_borrador(b: &Borrador) {
    if let Ok(t) = serde_json::to_string(b) {
        storage_set(&clave(), &t);
    }
}

/// Opciones del select de actividad (sin las capacitaciones, que cuentan como Entrenamiento 21st).
fn opciones_tipo(sel: &str) -> impl IntoView {
    let v = visible(sel).to_string();
    view! {
        {sel.is_empty().then(|| view! { <option value="" selected=true>"— Elegí la actividad —"</option> })}
        {ACTIVIDADES.iter().filter(|a| a.como.is_none()).map(|a| {
            view! { <option value=a.clave selected=a.clave == v>{a.nombre}</option> }
        }).collect_view()}
    }
}

#[component]
pub fn Nueva(datos: Datos) -> impl IntoView {
    let inicial = leer_borrador();
    // None = el nombre por defecto ("Revisión Soldados · 21/12/2026").
    let titulo_rev: RwSignal<Option<String>> = RwSignal::new(inicial.titulo_rev.clone());
    let borrador = RwSignal::new(Borrador { titulo_rev: None, ..inicial });
    let texto = RwSignal::new(String::new());
    let link = RwSignal::new(String::new());
    let tipo_manual = RwSignal::new(String::new());
    let orden = RwSignal::new(OrdenAsc::default());
    let ocupado = RwSignal::new(false);
    let plantel: RwSignal<Arc<Vec<FilaPlantel>>> = RwSignal::new(Arc::new(vec![]));
    let indice = Arc::new(Indice::nuevo((*datos.personas).clone()));
    spawn_local(async move {
        if let Ok(p) = plantel_bu().await {
            plantel.try_set(Arc::new(p));
        }
    });
    let texto_area = NodeRef::<leptos::html::Textarea>::new();

    let persistir = move || {
        let mut b = borrador.get_untracked();
        b.titulo_rev = titulo_rev.get_untracked();
        guardar_borrador(&b);
    };
    // Cada informe se lee una sola vez.
    let leidos = Memo::new(move |_| borrador.with(|b| b.informes.iter().map(|i| leer_informe(&i.texto)).collect::<Vec<Leido>>()));
    let previa_leida = Memo::new(move |_| {
        let t = texto.get();
        (!t.trim().is_empty()).then(|| leer_informe(&t))
    });

    let titulo_def = Memo::new(move |_| {
        let grupos: Vec<String> =
            borrador.with(|b| GRUPOS.iter().map(|g| g.0.to_string()).filter(|g| b.informes.iter().any(|x| x.cuenta.contains(g))).collect());
        format!("Revisión {} · {}", texto_grupos(&grupos), fecha_corta(hoy()))
    });

    // ---------------------------------------------------------- vista previa
    let ix = indice.clone();
    let previa = move || {
        let inf = previa_leida.get()?;
        let cuenta = borrador.with(|b| b.cuenta.clone());
        let rangos = rangos_de_grupos(&cuenta);
        let (si, no): (Vec<_>, Vec<_>) = inf.lineas.iter().cloned().partition(|l| rangos.contains(&norm_rango(&l.grado)));
        let lid: Vec<String> = si.iter().filter(|l| l.rol == "lider").map(|l| l.nombre.clone()).collect();
        let sub: Vec<String> = si.iter().filter(|l| l.rol == "sub").map(|l| l.nombre.clone()).collect();
        let manual = tipo_manual.get();
        let act = if manual.is_empty() { inf.actividad.clone() } else { manual };
        let (lugar, fecha) = lugar_fecha(&inf.titulo, hoy());
        let bu = previa_bu(&act, &inf, &link.get(), &ix, &plantel.get());
        let cuenta_como = actividad(&act).and_then(|a| tipo(a.tipo)).map(|t| t.1);
        Some(view! {
            <div class="asc-previa" id="asc-previa">
                <div class="asc-previa-cab"><span class="dato-etiqueta">"Título"</span>" "<strong>{if inf.titulo.is_empty() { "—".to_string() } else { inf.titulo.clone() }}</strong></div>
                <div class="asc-previa-cab"><span class="dato-etiqueta">"Actividad"</span>" "
                    <select class="entrada mini" id="asc-tipo" style="width:auto" on:change=move |e| tipo_manual.set(valor(&e))>{opciones_tipo(&act)}</select>" "
                    {cuenta_como.map(|t| view! { <span class="tenue">{format!("cuenta como {t}")}</span> })}" "
                    {inf.actividad.is_empty().then(|| view! { <span class="asc-error">"El título no está en el glosario: corregilo o elegí la actividad"</span> })}
                </div>
                <div class="asc-previa-cab"><span class="dato-etiqueta">"Lugar"</span>" "{if lugar.is_empty() { "—".to_string() } else { lugar }}" "<span class="dato-etiqueta">"Fecha"</span>" "
                    {match fecha {
                        Some(f) => view! { {fecha_corta(f)} }.into_any(),
                        None => view! { <span class="asc-error">"no se entiende en el título: se usa la del link"</span> }.into_any(),
                    }}
                </div>
                <div><strong>{si.len()}</strong>" cuentan"
                    {(!lid.is_empty()).then(|| format!(" · líder: {}", lid.join(", ")))}
                    {(!sub.is_empty()).then(|| format!(" · sublíder: {}", sub.join(", ")))}" "
                    {(!si.is_empty()).then(|| view! { <span class="tenue">{format!("({})", si.iter().map(|l| format!("{} {}", l.grado, l.nombre)).collect::<Vec<_>>().join(", "))}</span> })}
                </div>
                {(!no.is_empty()).then(|| view! {
                    <div class="tenue">{format!("{} no cuentan por rango: {}", no.len(), no.iter().map(|l| format!("{} {}", l.grado, l.nombre)).collect::<Vec<_>>().join(", "))}</div>
                })}
                {(!inf.no_leidas.is_empty()).then(|| view! {
                    <div class="asc-error">{format!("{} {} de participantes sin rango reconocible: {}", inf.no_leidas.len(), if inf.no_leidas.len() == 1 { "renglón" } else { "renglones" }, inf.no_leidas.join(" · "))}</div>
                })}
                {bu}
            </div>
        })
    };

    // ---------------------------------------------------------- agregar
    let marcar_cuenta = move |k: &'static str, si: bool, e: &web_sys::Event| {
        let mut c = borrador.with_untracked(|b| b.cuenta.clone());
        if si {
            if !c.iter().any(|x| x == k) {
                c.push(k.into());
            }
        } else {
            c.retain(|x| x != k);
        }
        if c.is_empty() {
            if let Some(t) = e.target() {
                use wasm_bindgen::JsCast;
                if let Ok(i) = t.dyn_into::<web_sys::HtmlInputElement>() {
                    i.set_checked(true);
                }
            }
            aviso_error("Marcá al menos Soldados o Cabos.");
            return;
        }
        let c: Vec<String> = GRUPOS.iter().map(|g| g.0.to_string()).filter(|g| c.contains(g)).collect();
        borrador.update(|b| b.cuenta = c);
        persistir();
    };
    let agregar = move |_| {
        let t = texto.get_untracked().trim().to_string();
        let l = link.get_untracked().trim().to_string();
        if t.is_empty() {
            return aviso_error("Pegá el mensaje del informe.");
        }
        if !es_link_valido(&l) {
            return aviso_error("Poné el link del mensaje del informe en Discord (https://discord.com/channels/…).");
        }
        if borrador.with_untracked(|b| b.informes.iter().any(|x| x.link == l)) {
            return aviso_error("Ese informe ya está cargado (mismo link).");
        }
        let inf = leer_informe(&t);
        if inf.lineas.is_empty() {
            return aviso_error("No se encontraron participantes. Tienen que estar como <SDO2 Taitus>, uno por renglón.");
        }
        let manual = tipo_manual.get_untracked();
        let elegida = if manual.is_empty() { visible(&inf.actividad).to_string() } else { manual };
        let act = if elegida.is_empty() || elegida == visible(&inf.actividad) { inf.actividad.clone() } else { elegida };
        let Some(a) = actividad(&act) else {
            return aviso_error("El título del informe no está en el glosario: corregilo o elegí la actividad.");
        };
        let cuenta = borrador.with_untracked(|b| b.cuenta.clone());
        let n_inf = borrador.with_untracked(|b| b.informes.len());
        borrador.update(|b| {
            b.informes.push(InformeAsc {
                titulo: if inf.titulo.is_empty() { format!("Informe {}", n_inf + 1) } else { inf.titulo.clone() },
                link: l,
                actividad: act.clone(),
                tipo: a.tipo.into(),
                cuenta: cuenta.clone(),
                texto: t,
            })
        });
        persistir();
        texto.set(String::new());
        link.set(String::new());
        tipo_manual.set(String::new());
        let rangos = rangos_de_grupos(&cuenta);
        let n = inf.lineas.iter().filter(|l| rangos.contains(&norm_rango(&l.grado))).count();
        aviso(format!("{} agregado: {n} participante{} cuentan.", nombre_actividad(&act), if n == 1 { "" } else { "s" }));
        if let Some(ta) = texto_area.get_untracked() {
            let _ = ta.focus();
        }
    };

    // ---------------------------------------------------------- informes cargados
    let lista_informes = move || {
        let b = borrador.get();
        let ls = leidos.get();
        if b.informes.is_empty() {
            return view! { <div class="vacio-chico">"Todavía no agregaste informes."</div> }.into_any();
        }
        let items = b
            .informes
            .iter()
            .enumerate()
            .map(|(i, inf)| {
                let leido = ls.get(i).cloned().unwrap_or_default();
                let rangos = rangos_de_grupos(&inf.cuenta);
                let si: Vec<_> = leido.lineas.iter().filter(|l| rangos.contains(&norm_rango(&l.grado))).collect();
                let lid = si.iter().find(|l| l.rol == "lider").map(|l| l.nombre.clone());
                let sub: Vec<String> = si.iter().filter(|l| l.rol == "sub").map(|l| l.nombre.clone()).collect();
                let titulo = if inf.titulo.is_empty() { format!("Informe {}", i + 1) } else { inf.titulo.clone() };
                let link = inf.link.clone();
                let act = super::lector::actividad_informe(inf);
                let inf_ver = inf.clone();
                let cuenta = inf.cuenta.clone();
                view! {
                    <li data-i=i><div class="asc-inf">
                        <strong>{titulo}</strong>
                        <span class="tenue">
                            {format!("{} cuentan de {}", si.len(), leido.lineas.len())}
                            {lid.map(|n| format!(" · líder {n}"))}
                            {(!sub.is_empty()).then(|| format!(" · sublíder {}", sub.join(", ")))}
                            {(!leido.no_leidas.is_empty()).then(|| view! { " · "<span class="asc-error">{format!("{} sin leer", leido.no_leidas.len())}</span> })}
                            " · "
                            {crate::util::url_segura(&link).then(|| view! { <a href=link.clone() target="_blank" rel="noopener noreferrer">"Informe ↗"</a> })}
                        </span>
                        <span class="asc-inf-opciones">
                            <select class="entrada mini" style="width:auto" on:change=move |e| {
                                let v = valor(&e);
                                if let Some(a) = actividad(&v) {
                                    borrador.update(|b| if let Some(x) = b.informes.get_mut(i) { x.actividad = v.clone(); x.tipo = a.tipo.into(); });
                                    persistir();
                                }
                            }>{opciones_tipo(&act)}</select>
                            {GRUPOS.iter().map(|(k, t)| {
                                let k = *k;
                                let marcado = cuenta.iter().any(|x| x == k);
                                view! {
                                    " "<label class="asc-check-mini"><input type="checkbox" checked=marcado on:change=move |e| {
                                        let si = tildado(&e);
                                        let mut c = borrador.with_untracked(|b| b.informes.get(i).map(|x| x.cuenta.clone()).unwrap_or_default());
                                        if si { if !c.iter().any(|x| x == k) { c.push(k.into()); } } else { c.retain(|x| x != k); }
                                        if c.is_empty() {
                                            use wasm_bindgen::JsCast;
                                            if let Some(inp) = e.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) { inp.set_checked(true); }
                                            aviso_error("Cada informe tiene que contar al menos Soldados o Cabos.");
                                            return;
                                        }
                                        let c: Vec<String> = GRUPOS.iter().map(|g| g.0.to_string()).filter(|g| c.contains(g)).collect();
                                        borrador.update(|b| if let Some(x) = b.informes.get_mut(i) { x.cuenta = c; });
                                        persistir();
                                    }/>" "{*t}</label>
                                }
                            }).collect_view()}
                        </span></div>
                        <button class="btn-link" on:click=move |_| ver_informes(vec![inf_ver.clone()])>"Ver"</button>
                        <button class="btn-link peligro" on:click=move |_| {
                            borrador.update(|b| { if i < b.informes.len() { b.informes.remove(i); } });
                            persistir();
                        }>"Quitar"</button>
                    </li>
                }
            })
            .collect_view();
        view! { <ol class="asc-lista">{items}</ol> }.into_any()
    };

    // ---------------------------------------------------------- resultado
    let datos_r = datos.clone();
    let resultado = move || {
        let b = borrador.get();
        if b.informes.is_empty() {
            return None;
        }
        let ls = leidos.get();
        let lista = recontar(&b.informes, &ls, "");
        let grupos: Vec<String> = GRUPOS.iter().map(|g| g.0.to_string()).filter(|g| b.informes.iter().any(|x| x.cuenta.contains(g))).collect();
        let informes = b.informes.clone();
        let lista2 = lista.clone();
        let guardar = move |_| {
            if ocupado.get_untracked() {
                return;
            }
            let t = titulo_rev.get_untracked().unwrap_or_default().trim().to_string();
            let cuerpo = json!({
                "titulo": if t.is_empty() { titulo_def.get_untracked() } else { t },
                "revision": if grupos.iter().any(|g| g == "cabos") { "tropa" } else { "soldados" },
                "informes": informes.clone(),
                "resultado": lista2.clone(),
            });
            ocupado.set(true);
            spawn_local(async move {
                let r: Result<Vec<Revision>, _> = de("ascensos_revisiones").insert(&cuerpo).await;
                ocupado.try_set(false);
                match r {
                    Ok(v) => {
                        borrador.try_update(|b| {
                            b.informes.clear();
                        });
                        titulo_rev.try_set(None);
                        persistir();
                        aviso("Revisión guardada. Ahora falta verificarla.");
                        if let Some(r) = v.first() {
                            ir_a(&format!("#/ascensos?id={}", r.id));
                        }
                    }
                    Err(e) => fallo(&e),
                }
            });
        };
        Some(view! {
            {resumen(&lista, b.informes.len())}
            <div class="envoltorio-tabla">{tabla_ascenso(lista, Arc::new(b.informes.clone()), orden, datos_r.clone())}</div>
            <section class="tarjeta asc-guardar">
                <div><h3>"Guardar revisión"</h3>
                    <p class="tenue">"Queda pública como "<strong>"sin verificar"</strong>". Ahí cualquiera puede corregir nombres repetidos o mal escritos antes de verificarla."</p></div>
                <div class="asc-guardar-form">
                    <input class="entrada" id="asc-nombre-rev" maxlength="120" prop:value=move || titulo_rev.get().unwrap_or_else(|| titulo_def.get())
                        on:input=move |e| { titulo_rev.set(Some(valor(&e))); persistir(); }/>
                    <button class="btn primario" id="asc-guardar" disabled=move || ocupado.get() on:click=guardar>"Guardar revisión"</button>
                </div>
            </section>
        })
    };

    let vaciar = move |_| {
        spawn_local(async move {
            let n = borrador.with_untracked(|b| b.informes.len());
            if !confirmar("Vaciar informes", &format!("¿Quitar los {n} informes cargados? El recuento se borra."), "Vaciar").await {
                return;
            }
            borrador.try_update(|b| b.informes.clear());
            titulo_rev.try_set(None);
            persistir();
        });
    };

    let glosario = ACTIVIDADES
        .iter()
        .map(|a| {
            let act = a.como.and_then(actividad).map(|x| x.nombre).unwrap_or(a.nombre);
            let bu = a.bu.map(nombre_col_bu).unwrap_or("–");
            view! { <tr><td class="v-nombre">{a.titulo}</td><td>{act}</td><td>{tipo(a.tipo).map(|t| t.1).unwrap_or("")}</td><td>{bu}</td></tr> }
        })
        .collect_view();

    view! {
        <div class="ascensos">
            <section class="tarjeta asc-carga">
                <h3>"Cargar informe"</h3>
                <p class="tenue" style="margin:2px 0 14px">"Copiá y pegá el mensaje del informe tal cual está en Discord: del título salen la actividad y la fecha, y de la lista los participantes. Repetí con cada informe y al final guardá la revisión."</p>
                <details class="asc-glosario"><summary>"Títulos que reconoce la web"</summary>
                    <div class="envoltorio-tabla"><table class="datos tabla-vista"><thead><tr><th>"Título del informe"</th><th>"Actividad"</th><th>"En ascensos cuenta como"</th><th>"En Actividad BU"</th></tr></thead>
                        <tbody>{glosario}</tbody></table></div></details>
                <div class="campo"><span>"Contabilizar de este informe"</span>
                    <div class="asc-cuenta">
                        {GRUPOS.iter().map(|(k, t)| {
                            let k = *k;
                            view! {
                                <label class="asc-check">
                                    <input type="checkbox" name="cuenta" value=k prop:checked=move || borrador.with(|b| b.cuenta.iter().any(|x| x == k))
                                        on:change=move |e| marcar_cuenta(k, tildado(&e), &e)/>
                                    <span><strong>{*t}</strong><small>{rangos_grupo(k).join(", ")}</small></span>
                                </label>
                            }
                        }).collect_view()}
                        <small class="tenue">"Queda marcado para los próximos informes hasta que lo cambies. Sargento en adelante nunca cuenta."</small>
                    </div>
                </div>
                <label class="campo"><span>"Link del informe en Discord"</span>
                    <input id="asc-link" type="url" class="mono" placeholder="https://discord.com/channels/…" prop:value=move || link.get() on:input=move |e| link.set(valor(&e))/>
                    <small class="ayuda-campo">"El link de este mismo informe: clic derecho en el mensaje → Copiar enlace del mensaje."</small></label>
                <label class="campo"><span>"Mensaje del informe"</span>
                    <textarea id="asc-texto" class="mono" spellcheck="false" node_ref=texto_area
                        placeholder="Pegá acá el mensaje completo del informe, con su título: REGISTRO DE … [LUGAR | FECHA]"
                        prop:value=move || texto.get() on:input=move |e| { tipo_manual.set(String::new()); texto.set(valor(&e)); }></textarea></label>
                {previa}
                <div class="asc-botones">
                    <button class="btn primario" id="asc-agregar" on:click=agregar>"+ Agregar informe"</button>
                    <span class="tenue" style="font-size:12.5px">"Participantes: un rango y un nombre por renglón. \"Líder / 1ero al mando\" o \"Sub-Líder / 2do al mando\" marcan el rol (no suman actividades, suman liderazgos)."</span>
                </div>
            </section>
            <section class="tarjeta">
                <div class="asc-cab"><h3>"Informes cargados "<span class="etiqueta" id="asc-n">{move || borrador.with(|b| b.informes.len())}</span></h3>
                    <button class="btn chico peligro" id="asc-vaciar" hidden=move || borrador.with(|b| b.informes.is_empty()) on:click=vaciar>"Vaciar todo"</button></div>
                <div id="asc-informes">{lista_informes}</div>
            </section>
            <section id="asc-resultado">{resultado}</section>
        </div>
    }
}

/// Quiénes del informe suman en Actividad BU (solo Misión y Entrenamiento BU).
fn previa_bu(act: &str, inf: &Leido, link: &str, ix: &Indice, plantel: &[FilaPlantel]) -> Option<AnyView> {
    let col = actividad(act)?.bu?;
    let f = fecha_informe(&InformeAsc { titulo: inf.titulo.clone(), link: link.to_string(), ..Default::default() }, None);
    let ids = ids_bu_del_mes(plantel, f.year(), f.month());
    let mut suman: Vec<(i64, String)> = vec![];
    let mut dudosos: Vec<String> = vec![];
    let nombres: HashMap<i64, String> = ix.personas.iter().map(|p| (p.id, p.nombre.clone())).collect();
    for l in &inf.lineas {
        let r = identificar(l, ix, &ids);
        if let Some(id) = r.id {
            if !suman.iter().any(|x| x.0 == id) {
                suman.push((id, nombres.get(&id).cloned().unwrap_or_else(|| l.nombre.clone())));
            }
        } else if col != "misiones" || r.repetido || r.anterior {
            dudosos.push(l.nombre.clone());
        }
    }
    let n = suman.len();
    Some(
        view! {
            <div><span class="dato-etiqueta">"Actividad BU"</span>" "{format!("{}, {} {}: ", nombre_col_bu(col), nombre_mes(f.month()), f.year())}
                <strong>{n}</strong>" suman al verificar"
                {(n > 0).then(|| view! { " "<span class="tenue">{format!("({})", suman.iter().map(|x| x.1.clone()).collect::<Vec<_>>().join(", "))}</span> })}
                {(!dudosos.is_empty()).then(|| view! { " · "<span class="asc-error">{format!("{} como petición: {}", dudosos.len(), dudosos.join(", "))}</span> })}
            </div>
        }
        .into_any(),
    )
}
