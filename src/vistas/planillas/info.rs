//! Blackout Unit — pestaña "Información de la subdivisión" (`#/bu?ver=info`, spec C §4).

use std::collections::HashMap;
use std::sync::Arc;

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::Value;

use super::datos::{self, CeldaAnio};
use super::{anchos, hoy_am, tras_dibujar};
use crate::modelos::{comparar_nombres, Actividad, Miembro};
use crate::sb::realtime::suscribir_vista;
use crate::util::{self, formato_num, nombre_mes, numero};

/// Pestañas de la sección: la planilla o la información.
pub(crate) fn pestanas(activa: &'static str) -> impl IntoView {
    view! {
        <div class="pestanas-vista bu-pestanas">
            <a href="#/bu" class={if activa == "planilla" { "activa" } else { "" }}>"📋 Planilla de actividad"</a>
            <a href="#/bu?ver=info" class={if activa == "info" { "activa" } else { "" }}>"📊 Información de la subdivisión"</a>
        </div>
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct DatosInfo {
    por_id: Arc<HashMap<i64, Miembro>>,
    actuales: Vec<Miembro>,
    regs: Arc<Vec<CeldaAnio>>,
    tries: Arc<Vec<Actividad>>,
}

async fn cargar_info(anio: i32) -> crate::api::R<DatosInfo> {
    datos::invalidar_actuales_bu();
    let (personas, regs, tries) =
        futures::join!(crate::api::listar_personas(), datos::listar_registros_anio("bu", anio), datos::actividades_tipo("try_bu"));
    let personas = personas?;
    let actuales_ids = datos::actuales_bu(&personas).await?;
    let por_id: HashMap<i64, Miembro> = personas.into_iter().map(|p| (p.id, p)).collect();
    let actuales = actuales_ids.iter().filter_map(|id| por_id.get(id).cloned()).collect();
    let mut tries: Vec<Actividad> = tries.unwrap_or_default().into_iter().filter(|a| !a.anulada && !a.rechazada).collect();
    tries.sort_by(|a, b| format!("{}{}", b.fecha, b.hora).cmp(&format!("{}{}", a.fecha, a.hora)));
    Ok(DatosInfo { por_id: Arc::new(por_id), actuales, regs: Arc::new(regs?), tries: Arc::new(tries) })
}

#[component]
pub fn InfoBU() -> impl IntoView {
    let (anio, mes) = hoy_am();
    let datos_s = RwSignal::new(None::<Result<DatosInfo, String>>);
    let periodo_top = RwSignal::new("mes");
    let ver_todas = RwSignal::new(false);
    let cargar = move || {
        spawn_local(async move {
            let r = cargar_info(anio).await.map_err(|e| e.mensaje);
            // Un error de una recarga en segundo plano no borra lo que ya se ve.
            if r.is_ok() || datos_s.try_with_untracked(|d| d.is_none()).unwrap_or(false) {
                datos_s.try_set(Some(r));
            }
        });
    };
    cargar();
    suscribir_vista(&["registros", "actividades"], cargar);

    let cont = NodeRef::<leptos::html::Div>::new();
    Effect::new(move |_| {
        datos_s.track();
        ver_todas.track();
        spawn_local(async move {
            tras_dibujar().await;
            if let Some(el) = cont.get_untracked() {
                anchos::ajustar(&el);
            }
        });
    });

    view! {
        {pestanas("info")}
        <div id="bu-info" node_ref=cont on:mouseover=anchos::titulo_cortado>
            {move || match datos_s.get() {
                None => view! { <div class="vacio">"Cargando…"</div> }.into_any(),
                Some(Err(e)) => view! { <div class="vacio">{e}</div> }.into_any(),
                Some(Ok(d)) => view! {
                    <div class="bu-info-grid">
                        {bloque_miembros(&d, anio, mes)}
                        {let d2 = d.clone(); move || bloque_tops(&d2, anio, mes, periodo_top)}
                    </div>
                    {bloque_tries(&d, ver_todas)}
                }
                .into_any(),
            }}
        </div>
    }
}

fn bloque_miembros(d: &DatosInfo, anio: i32, mes: u32) -> impl IntoView {
    let orden = [
        ("comandantes", "Comandantes"),
        ("oficiales", "Oficiales"),
        ("suboficiales", "Suboficiales"),
        ("cabos", "Cabos"),
        ("soldados", "Soldados"),
        ("otros", "Otros"),
    ];
    let mut por_cat: HashMap<&str, usize> = HashMap::new();
    for p in &d.actuales {
        *por_cat.entry(util::categoria_de_rango(p.grado()).unwrap_or("otros")).or_default() += 1;
    }
    view! {
        <section class="tarjeta bu-bloque bu-miembros">
            <div class="bu-sobre">"Miembros actuales"</div>
            <div class="bu-num-grande">{d.actuales.len()}</div>
            <div class="bu-sub">{format!("en la planilla de {} {anio}", nombre_mes(mes))}</div>
            <div class="bu-cats">
                {orden.iter().filter_map(|(c, t)| por_cat.get(c).map(|n| view! { <span><b>{*n}</b>{format!(" {t}")}</span> })).collect_view()}
            </div>
        </section>
    }
}

#[derive(Default)]
struct Suma {
    id: i64,
    total: f64,
    a: f64,
    b: f64,
}

fn bloque_tops(d: &DatosInfo, anio: i32, mes: u32, periodo: RwSignal<&'static str>) -> impl IntoView {
    let es_mes = periodo.get() == "mes";
    let suma = |ca: &str, cb: &str| -> Vec<Suma> {
        let mut m: HashMap<i64, Suma> = HashMap::new();
        for r in d.regs.iter().filter(|r| !es_mes || r.mes == mes) {
            if r.columna != ca && r.columna != cb {
                continue;
            }
            let v = numero(r.valor.as_deref().unwrap_or(""));
            if v == 0.0 {
                continue;
            }
            let x = m.entry(r.miembro_id).or_insert_with(|| Suma { id: r.miembro_id, ..Default::default() });
            x.total += v;
            if r.columna == ca {
                x.a += v;
            } else {
                x.b += v;
            }
        }
        let mut l: Vec<Suma> = m.into_values().filter(|x| d.por_id.contains_key(&x.id)).collect();
        l.sort_by(|x, y| {
            y.total
                .partial_cmp(&x.total)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| comparar_nombres(&d.por_id[&x.id].nombre, &d.por_id[&y.id].nombre))
        });
        l.truncate(5);
        l
    };
    let det = |x: &Suma, ta: &str, tb: &str| {
        [
            (x.a != 0.0).then(|| format!("{} {ta}", formato_num(x.a))),
            (x.b != 0.0).then(|| format!("{} {tb}", formato_num(x.b))),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    };
    let top = |titulo: &str, icono: &str, lista: Vec<Suma>, ta: &str, tb: &str| {
        let max = lista.first().map(|x| x.total).unwrap_or(1.0).max(f64::MIN_POSITIVE);
        let cuerpo = if lista.is_empty() {
            view! { <div class="vacio-chico">{if es_mes { "Nadie todavía este mes." } else { "Nadie todavía este año." }}</div> }.into_any()
        } else {
            view! {
                <ol class="top-lista">
                    {lista.iter().enumerate().map(|(i, x)| {
                        let p = &d.por_id[&x.id];
                        view! {
                            <li class="top-item">
                                <span class=format!("top-pos p{}", i + 1)>{i + 1}</span>
                                <div class="bu-top-quien">
                                    <a class="link-perfil" href=format!("#/perfil?id={}", p.id)><strong>{p.grado().to_string()}</strong>{format!(" {}", p.nombre)}</a>
                                    <small>{det(x, ta, tb)}</small>
                                    <div class="bu-barra"><i style=format!("width:{}%", (x.total / max * 100.0).round())></i></div>
                                </div>
                                <b class="bu-top-n">{formato_num(x.total)}</b>
                            </li>
                        }
                    }).collect_view()}
                </ol>
            }
            .into_any()
        };
        view! { <div class="bu-top"><h4>{format!("{icono} {titulo}")}</h4>{cuerpo}</div> }
    };
    view! {
        <section class="tarjeta bu-bloque bu-tops">
            <div class="bu-tops-cab">
                <div class="bu-sobre">"Los más activos de la BU"</div>
                <div class="selector-modo">
                    <button data-top="mes" class={if es_mes { "activo" } else { "" }} on:click=move |_| periodo.set("mes")>{nombre_mes(mes)}</button>
                    <button data-top="anio" class={if es_mes { "" } else { "activo" }} on:click=move |_| periodo.set("anio")>{format!("Todo {anio}")}</button>
                </div>
            </div>
            <div class="bu-tops-grid">
                {top("Entrenamientos BU", "🎯", suma("ent_bu_ent", "ent_bu_part"), "como entrenador", "como participante")}
                {top("Trys BU", "🛡", suma("try_org", "try_ayuda"), "organizadas", "como ayudante")}
            </div>
            <p class="ayuda" style="margin-bottom:0">"Sale de la planilla de Actividad BU (lo registrado con \"Registrar actividad\" y lo cargado a mano)."</p>
        </section>
    }
}

fn lista_res(a: &Actividad, k: &str) -> Vec<Value> {
    a.resultados.as_ref().and_then(|r| r.get(k)).and_then(|v| v.as_array()).cloned().unwrap_or_default()
}

/// `"HCEU y {staff}"`, `"HCEU"` o `"{staff}"`.
pub(crate) fn staff_de(r: Option<&Value>) -> String {
    let Some(r) = r else { return String::new() };
    let hceu = r.get("hceu").and_then(Value::as_bool).unwrap_or(false);
    let staff = r.get("staff").and_then(Value::as_str).unwrap_or("");
    [if hceu { "HCEU" } else { "" }, staff].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" y ")
}

fn persona_res(x: &Value) -> String {
    let g = x.get("grado").and_then(Value::as_str).unwrap_or("");
    let n = x.get("nombre").and_then(Value::as_str).unwrap_or("");
    if g.is_empty() {
        n.to_string()
    } else {
        format!("{g} {n}")
    }
}

fn bloque_tries(d: &DatosInfo, ver_todas: RwSignal<bool>) -> impl IntoView {
    const MAX: usize = 12;
    let t = d.tries.clone();
    let n = t.len();
    let pas = |a: &Actividad| lista_res(a, "pasaron").len();
    let nop = |a: &Actividad| lista_res(a, "no_pasaron").len();
    let s_pas: usize = t.iter().map(pas).sum();
    let s_no: usize = t.iter().map(nop).sum();
    let pct = |a: usize, b: usize| if b > 0 { ((a as f64) / (b as f64) * 100.0).round() as i64 } else { 0 };
    let prom = |s: usize| if n > 0 { formato_num(((s as f64) / (n as f64) * 10.0).round() / 10.0) } else { "0".into() };
    let por_id = d.por_id.clone();
    let nombre_de = move |id: &i64| match por_id.get(id) {
        Some(p) => p.nombre_completo(),
        None => "Alguien que ya no está".into(),
    };
    let lista_nombres = move |ids: &[i64]| -> AnyView {
        if ids.is_empty() {
            view! { <span class="tenue">"—"</span> }.into_any()
        } else {
            ids.iter().map(&nombre_de).collect::<Vec<_>>().join(", ").into_any()
        }
    };
    let stats = view! {
        <div class="bu-stats">
            <div><b>{n}</b><span>"Trys registradas"</span></div>
            <div class="ok"><b>{prom(s_pas)}</b><span>"Ingresan por try (promedio)"</span></div>
            <div class="mal"><b>{prom(s_no)}</b><span>"No ingresan por try (promedio)"</span></div>
            <div><b>{format!("{}%", pct(s_pas, s_pas + s_no))}</b><span>"Aprobación general"</span></div>
        </div>
    };
    if n == 0 {
        return view! {
            <section class="tarjeta bu-bloque bu-tries">
                <div class="bu-sobre">"Trys BU"</div>
                {stats}
                <div class="vacio-chico">
                    "Todavía no hay ninguna Try BU registrada. Se cargan desde "<a href="#/actividad">"Registrar actividad"</a>" → Organización Try BU."
                </div>
            </section>
        }
        .into_any();
    }
    let u = t[0].clone();
    let fecha_larga = util::parse_fecha(&u.fecha).map(util::fecha_larga).unwrap_or_default();
    let staff = staff_de(u.resultados.as_ref());
    let ingresaron = lista_res(&u, "pasaron").iter().map(persona_res).collect::<Vec<_>>().join(", ");
    let link_u = u.link.clone();
    let ultima = view! {
        <div class="bu-ultima">
            <div class="bu-ultima-cab">
                <div>
                    <span class="bu-sobre">"Última Try BU"</span>
                    <h3>{fecha_larga}{(!u.hora.is_empty()).then(|| view! { " "<small>{format!("· {}", u.hora)}</small> })}</h3>
                </div>
                {util::url_segura(&link_u).then(|| view! { <a class="btn chico" href=link_u.clone() target="_blank" rel="noopener noreferrer">"Ver informe ↗"</a> })}
            </div>
            <div class="bu-ultima-cuerpo">
                <div class="bu-ultima-gente">
                    <div><span>"Organizó"</span><div>{lista_nombres(&u.participantes)}</div></div>
                    <div><span>"Ayudantes"</span><div>{if u.ayudantes.is_empty() { view! { <span class="tenue">"Ninguno"</span> }.into_any() } else { lista_nombres(&u.ayudantes) }}</div></div>
                    {(!staff.is_empty()).then(|| view! { <div><span>"Staff"</span><div>{staff.clone()}</div></div> })}
                    {(pas(&u) > 0).then(|| view! { <div><span>"Ingresaron"</span><div>{ingresaron.clone()}</div></div> })}
                </div>
                <div class="bu-ultima-res">
                    <div class="ok"><b>{pas(&u)}</b><span>"Ingresaron"</span></div>
                    <div class="mal"><b>{nop(&u)}</b><span>"No ingresaron"</span></div>
                </div>
            </div>
        </div>
    };
    let filas = t
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let (p, q) = (pas(x), nop(x));
            let tot = p + q;
            let porc = pct(p, tot);
            let fecha = util::parse_fecha(&x.fecha).map(|d| d.format("%d/%m/%y").to_string()).unwrap_or_default();
            let nombres_pas = lista_res(x, "pasaron").iter().map(persona_res).collect::<Vec<_>>().join("\n");
            let link = x.link.clone();
            let extra = i >= MAX;
            view! {
                <tr hidden={move || extra && !ver_todas.get()}>
                    <td>{fecha}{(!x.hora.is_empty()).then(|| view! { " "<small class="tenue">{x.hora.clone()}</small> })}</td>
                    <td>{lista_nombres(&x.participantes)}</td>
                    <td class="num" title=nombres_pas><b class="bu-ok">{p}</b></td>
                    <td class="num"><b class="bu-mal">{q}</b></td>
                    <td>
                        <div class="bu-barra" title=format!("{porc}% ingresó")><i style=format!("width:{porc}%")></i></div>
                        <small>{if tot > 0 { format!("{porc}%") } else { "—".into() }}</small>
                    </td>
                    <td>{util::url_segura(&link).then(|| view! { <a href=link.clone() target="_blank" rel="noopener noreferrer">"Informe ↗"</a> })}</td>
                </tr>
            }
        })
        .collect_view();
    view! {
        <section class="tarjeta bu-bloque bu-tries">
            <div class="bu-sobre">"Trys BU"</div>
            {stats}
            {ultima}
            <h4 class="bu-h4">"Historial de trys"</h4>
            <div class="envoltorio-tabla bu-historial">
                <table class="datos">
                    <thead>
                        <tr>
                            <th>"Fecha"</th>
                            <th data-ancho-min="160">"Organizó"</th>
                            <th class="num">"Ingresaron"</th>
                            <th class="num">"No ingresaron"</th>
                            <th data-ancho-min="140">"% que ingresó"</th>
                            <th></th>
                        </tr>
                    </thead>
                    <tbody>{filas}</tbody>
                </table>
            </div>
            {move || (n > MAX && !ver_todas.get()).then(|| view! {
                <button class="btn chico" id="bu-ver-todas" on:click=move |_| ver_todas.set(true)>{format!("Ver las {n} trys")}</button>
            })}
        </section>
    }
    .into_any()
}
