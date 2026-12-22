//! Informar inactividad (formulario + "Tus avisos") e Inactividades (gestión de la Comandancia).
//!
//! Mejoras respecto del original (spec C §11):
//! - "Hoy", los estados (En curso / Programada / Finalizada) y los días que quedan usan la fecha de España sincronizada con el
//!   servidor, no la del navegador.
//! - "Tus avisos" trae solo los propios y la Comandancia solo los vigentes y las últimas 15 anuladas (el original bajaba todo
//!   el historial de todos en cada cambio).
//! - Aviso de superposición: si ya tenés un aviso vigente que se pisa con las fechas, se avisa y se pide confirmación.

use std::collections::HashMap;

use chrono::{Duration, NaiveDate};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;
use wasm_bindgen::JsCast;

use crate::api;
use crate::config;
use crate::enlaces;
use crate::estado::{app, Ruta};
use crate::modelos::{Inactividad, Miembro};
use crate::sb::realtime::suscribir_vista;
use crate::sb::rest::{de, rpc};
use crate::sb::Error;
use crate::ui::fecha::SelectorFecha;
use crate::ui::{aviso, aviso_error, confirmar, fallo, valor, Vacio};
use crate::util::{self, fecha_corta_str, iso, parse_fecha, plural};

use super::actividad::copiar_texto;

// ------------------------------------------------------------------ constantes

/// (clave, nombre, ayuda)
const TIPOS: [(&str, &str, &str); 2] = [
    ("total", "Inactividad", "No vas a poder participar de nada."),
    ("parcial", "Reducción de actividad", "Vas a estar con menos actividad (semi-activo)."),
];
const DURACIONES: [(i64, &str); 6] = [(7, "1 semana"), (14, "2 semanas"), (21, "3 semanas"), (30, "1 mes"), (60, "2 meses"), (0, "Otra")];
/// Mínimo: una semana (igual que en la base).
const MIN_DIAS: i64 = 7;
/// Igual que en la base (hasta - desde <= 120).
const MAX_DIAS: i64 = 121;

fn nombre_tipo(t: &str) -> String {
    TIPOS.iter().find(|x| x.0 == t).map(|x| x.1.to_string()).unwrap_or_else(|| t.to_string())
}

/// Días de `a` a `b`, ambos inclusive.
fn dias_entre(a: NaiveDate, b: NaiveDate) -> i64 {
    (b - a).num_days() + 1
}
fn dias_entre_str(a: &str, b: &str) -> i64 {
    match (parse_fecha(a), parse_fecha(b)) {
        (Some(a), Some(b)) => dias_entre(a, b),
        _ => 0,
    }
}

/// "1 semana", "2 meses"… o los días, si no es redondo.
fn tiempo(n: i64) -> String {
    if n % 30 == 0 {
        plural(n / 30, "mes", "meses")
    } else if n % 7 == 0 {
        plural(n / 7, "semana", "semanas")
    } else {
        plural(n, "día", "días")
    }
}

fn informe(tipo: &str, desde: NaiveDate, hasta: NaiveDate, motivo: &str) -> String {
    let corta = |d: NaiveDate| d.format("%d/%m").to_string();
    let razon = motivo.trim().split('\n').map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    format!(
        "__**Informo {}:**__\n> __Tiempo:__ {} ({} al {})\n> __Razón:__ {}",
        if tipo == "total" { "inactividad" } else { "reducción" },
        tiempo(dias_entre(desde, hasta)),
        corta(desde),
        corta(hasta),
        razon
    )
}

/// (texto, clase) del estado de un aviso.
fn estado(x: &Inactividad, hoy: &str) -> (&'static str, &'static str) {
    if x.anulada {
        ("Anulada", "")
    } else if x.cancelada {
        ("Cancelada", "")
    } else if hoy < x.desde.as_str() {
        ("Programada", "programada")
    } else if hoy > x.hasta.as_str() {
        ("Finalizada", "")
    } else {
        ("En curso", "en-curso")
    }
}

/// Primero las que están en curso o programadas.
fn en_vigor(x: &Inactividad, hoy: &str) -> bool {
    !x.cancelada && estado(x, hoy).0 != "Finalizada"
}

fn link_seguro(l: &str) -> Option<String> {
    util::url_segura(l).then(|| l.to_string())
}

fn abrir_pestana(url: &str) {
    let _ = util::window().open_with_url_and_target_and_features(url, "_blank", "noopener");
}

// ------------------------------------------------------------------ informar inactividad

#[component]
pub fn InformarInactividad() -> impl IntoView {
    let a = app();
    let mi_perfil = a.mi_perfil_id();
    let carga: RwSignal<Option<Result<Option<Miembro>, String>>> = RwSignal::new(None);
    let mias: RwSignal<Option<Vec<Inactividad>>> = RwSignal::new(None);
    let ronda = RwSignal::new(0u32);

    let cargar_mias = {
        let mi_perfil = mi_perfil.clone();
        move || {
            let mi_perfil = mi_perfil.clone();
            spawn_local(async move {
                let r: Result<Vec<Inactividad>, Error> =
                    de("inactividades").select("*").eq("autor_perfil", &mi_perfil).order("desde", false).order("id", false).todos().await;
                match r {
                    Ok(l) => {
                        mias.try_set(Some(l));
                    }
                    Err(e) => {
                        if mias.try_get_untracked().flatten().is_none() {
                            fallo(&e);
                            mias.try_set(Some(vec![]));
                        }
                    }
                }
            });
        }
    };
    let mi_id = a.mi_miembro_id();
    spawn_local(async move {
        let r = match mi_id {
            Some(id) => api::obtener_miembro(id).await,
            None => Ok(None),
        };
        if let Err(e) = &r {
            fallo(e);
        }
        carga.try_set(Some(r.map_err(|e| e.mensaje)));
    });
    cargar_mias();
    suscribir_vista(&["inactividades"], cargar_mias.clone());

    let cancelar = {
        let cargar_mias = cargar_mias.clone();
        move |x: Inactividad| {
            let cargar_mias = cargar_mias.clone();
            spawn_local(async move {
                let msg = format!(
                    "Se cancela tu aviso del {} al {}. Deja de aparecer en las tablas (también los días que ya pasaron).",
                    fecha_corta_str(&x.desde),
                    fecha_corta_str(&x.hasta)
                );
                if !confirmar("Cancelar inactividad", &msg, "Cancelar inactividad").await {
                    return;
                }
                match de("inactividades").eq("id", x.id).update::<Inactividad, _>(&json!({ "cancelada": true })).await {
                    Ok(_) => aviso("Inactividad cancelada."),
                    Err(e) => fallo(&e),
                }
                cargar_mias();
            });
        }
    };
    let lista_mias = move || {
        let Some(mut l) = mias.get() else { return view! { <div class="vacio-chico">"Cargando…"</div> }.into_any() };
        if l.is_empty() {
            return view! { <div class="vacio-chico">"Todavía no informaste ninguna inactividad."</div> }.into_any();
        }
        let hoy = iso(util::hoy());
        l.sort_by(|a, b| b.desde.cmp(&a.desde).then(b.id.cmp(&a.id)));
        l.sort_by_key(|x| !en_vigor(x, &hoy));
        l.into_iter()
            .take(4)
            .map(|x| {
                let (txt, clase) = estado(&x, &hoy);
                let vigente = en_vigor(&x, &hoy);
                let color = if !vigente {
                    "var(--borde-fuerte)"
                } else if x.tipo == "total" {
                    "var(--peligro)"
                } else {
                    "#facc15"
                };
                let x2 = x.clone();
                let cancelar = cancelar.clone();
                view! {
                    <div class="mia" class:pasada=!vigente style=format!("--c:{color}")>
                        <div class="mia-cab"><strong>{nombre_tipo(&x.tipo)}</strong><span class=format!("etiqueta estado-inact {clase}")>{txt}</span></div>
                        <div class="mia-con">{format!("{} al {} · {}", fecha_corta_str(&x.desde), fecha_corta_str(&x.hasta), plural(dias_entre_str(&x.desde, &x.hasta), "día", "días"))}</div>
                        <div class="mia-con">{x.motivo.clone()}</div>
                        <div class="mia-pie"><a href=link_seguro(&x.link) target="_blank" rel="noopener noreferrer">"Aviso ↗"</a>
                            {vigente.then(|| view! { <button class="btn chico" on:click=move |_| cancelar(x2.clone())>"Cancelar"</button> })}
                        </div>
                    </div>
                }
            })
            .collect_view()
            .into_any()
    };

    let panel = move || match carga.get() {
        None => view! { <Vacio texto="Cargando…"/> }.into_any(),
        Some(Err(m)) => view! { <Vacio texto=format!("No se pudo cargar: {m}")/> }.into_any(),
        Some(Ok(None)) => view! {
            <h3>"Informar inactividad"</h3>
            <p style="color:var(--texto-2);line-height:1.5;margin:0">
                "Tu cuenta todavía no está vinculada a un miembro de la legión, así que no podés informar inactividad. Pedile a un administrador que la vincule desde "
                <strong>"Usuarios y rangos"</strong>"."
            </p>
        }
        .into_any(),
        Some(Ok(Some(yo))) => {
            ronda.track();
            let cargar_mias = cargar_mias.clone();
            view! { <FormInactividad yo=yo mias=mias ronda=ronda al_enviar=Callback::new(move |_| cargar_mias())/> }.into_any()
        }
    };

    view! {
        <div class="formu-pagina">
            <div class="formu-cols">
                <section class="tarjeta formu-tarjeta" id="panel-inact">{panel}</section>
                <aside class="tarjeta formu-lado"><div class="formu-lado-cab"><h3>"Tus avisos"</h3></div><div id="mis-inact">{lista_mias}</div></aside>
            </div>
        </div>
    }
}

#[component]
fn FormInactividad(yo: Miembro, mias: RwSignal<Option<Vec<Inactividad>>>, ronda: RwSignal<u32>, al_enviar: Callback<()>) -> impl IntoView {
    let hoy = util::hoy();
    let tipo = RwSignal::new("total");
    let dias = RwSignal::new(MIN_DIAS);
    // El regreso es el día siguiente al último día inactivo ("hasta").
    let regreso = RwSignal::new(iso(hoy + Duration::days(MIN_DIAS)));
    let motivo = RwSignal::new(String::new());
    let link = RwSignal::new(String::new());
    let enviando = RwSignal::new(false);
    let caja_regreso = NodeRef::<leptos::html::Div>::new();
    let input_link = NodeRef::<leptos::html::Input>::new();

    let hasta = move || parse_fecha(&regreso.get()).map(|r| r - Duration::days(1));
    // Elegir la fecha a mano pasa a "Otra", salvo que coincida con una duración.
    Effect::new(move |_| {
        if let Some(h) = hasta() {
            let n = dias_entre(hoy, h);
            dias.set(if DURACIONES.iter().any(|(d, _)| *d == n) { n } else { 0 });
        }
    });
    let problema = move || -> String {
        let Some(h) = hasta() else { return "Elegí las fechas.".into() };
        if h < hoy {
            return "La fecha \"Hasta\" no puede ser anterior a \"Desde\".".into();
        }
        let n = dias_entre(hoy, h);
        if n < MIN_DIAS {
            "El mínimo es de 1 semana.".into()
        } else if n > MAX_DIAS {
            format!("El máximo es de {MAX_DIAS} días. Si necesitás más, avisá a un comandante.")
        } else {
            String::new()
        }
    };
    // Mejora: avisos propios vigentes que se pisan con estas fechas.
    let superpuesto = move || -> Option<Inactividad> {
        let h = iso(hasta()?);
        let d = iso(hoy);
        mias.with(|l| l.as_ref().and_then(|l| l.iter().find(|x| !x.cancelada && !x.anulada && x.desde <= h && x.hasta >= d).cloned()))
    };
    let listo = move || problema().is_empty() && motivo.with(|m| m.trim().chars().count() >= 5);
    let texto_informe = move || match hasta() {
        Some(h) if listo() => informe(tipo.get(), hoy, h, &motivo.get()),
        _ => "Completá la duración y el motivo para generar el informe.".into(),
    };
    let resumen = move || {
        let p = problema();
        if !p.is_empty() {
            return view! { <span style="color:var(--peligro)">{p}</span> }.into_any();
        }
        let h = hasta().unwrap_or(hoy);
        let n = dias_entre(hoy, h);
        let pisa = superpuesto().map(|x| {
            view! {
                <br/><span class="tenue">{format!("Ya tenés un aviso del {} al {} que se superpone con estas fechas.", fecha_corta_str(&x.desde), fecha_corta_str(&x.hasta))}</span>
            }
        });
        view! {
            <strong>{nombre_tipo(tipo.get())}</strong>
            {format!(" del {} al {} · {} día{}", util::fecha_corta(hoy), util::fecha_corta(h), n, if n == 1 { "" } else { "s" })}
            {pisa}
        }
        .into_any()
    };
    let elegir_chip = move |d: i64| {
        dias.set(d);
        if d > 0 {
            regreso.set(iso(hoy + Duration::days(d)));
        } else if let Some(b) = caja_regreso
            .get_untracked()
            .and_then(|c| c.query_selector(".sel-fecha-btn").ok().flatten())
            .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
        {
            b.click();
        }
    };
    let canal = Memo::new(|_| enlaces::canal("inactividad"));
    let copiar = move |_| {
        let Some(h) = hasta() else { return };
        let texto = informe(tipo.get_untracked(), hoy, h, &motivo.get_untracked());
        spawn_local(async move {
            let ok = copiar_texto(&texto).await;
            if let Some(c) = canal.get_untracked() {
                abrir_pestana(&c);
            }
            if ok {
                aviso("Informe copiado. Pegalo en el canal de Discord y mandalo.");
            } else {
                aviso_error("No se pudo copiar solo: seleccioná el informe y copialo a mano.");
            }
            if let Some(i) = input_link.try_get_untracked().flatten() {
                let _ = i.focus();
            }
        });
    };
    let yo_id = yo.id;
    let enviar = move |e: leptos::ev::SubmitEvent| {
        e.prevent_default();
        if enviando.get_untracked() {
            return;
        }
        let l = link.get_untracked().trim().to_string();
        if !util::es_link_discord(&l) {
            aviso_error("El link tiene que ser un enlace de Discord (https://discord.com/…).");
            return;
        }
        let p = problema();
        if !p.is_empty() {
            aviso_error(p);
            return;
        }
        let Some(h) = hasta() else { return };
        let pisa = superpuesto();
        let cuerpo = json!({
            "miembro_id": yo_id, "tipo": tipo.get_untracked(), "motivo": motivo.get_untracked().trim(),
            "link": l, "desde": iso(hoy), "hasta": iso(h),
        });
        enviando.set(true);
        spawn_local(async move {
            if let Some(x) = pisa {
                let msg = format!(
                    "Ya tenés un aviso del {} al {} que se superpone con estas fechas. ¿Querés enviar este también?",
                    fecha_corta_str(&x.desde),
                    fecha_corta_str(&x.hasta)
                );
                if !confirmar("Aviso superpuesto", &msg, "Enviar igual").await {
                    enviando.try_set(false);
                    return;
                }
            }
            match de("inactividades").insert::<Inactividad, _>(&cuerpo).await {
                Ok(_) => {
                    aviso("Aviso de inactividad enviado.");
                    al_enviar.run(());
                    ronda.try_update(|v| *v += 1);
                }
                Err(e) => {
                    fallo(&e);
                    enviando.try_set(false);
                }
            }
        });
    };

    let icono = config::svg_icono("inactividad", "☾");
    let titulo_yo = format!("{} {}", yo.grado(), yo.nombre);
    let hoy_txt = format!(
        "Hoy, {}, {} de {}",
        util::DIAS_LARGOS[util::dia_semana(hoy)],
        chrono::Datelike::day(&hoy),
        util::nombre_mes(chrono::Datelike::month(&hoy)).to_lowercase()
    );
    view! {
        <header class="nom-cabecera"><span class="nom-icono" inner_html=icono></span>
            <div><h2>"Informar inactividad"</h2><p>"Informás como "<strong>{titulo_yo}</strong></p></div></header>
        <form id="form-inact" on:submit=enviar>
            <div class="campo"><span>"Tipo de inactividad"</span>
                <div class="opciones-tarjeta">
                    {TIPOS.iter().map(|&(k, n, ayuda)| view! {
                        <label class="opcion-tarjeta">
                            <input type="radio" name="tipo" value=k prop:checked=move || tipo.get() == k on:change=move |_| tipo.set(k)/>
                            <span><strong>{n}</strong><small>{ayuda}</small></span>
                        </label>
                    }).collect_view()}
                </div>
            </div>
            <div class="campo"><span>"Duración"</span>
                <div class="chips-duracion" id="chips-duracion">
                    {DURACIONES.iter().map(|&(d, t)| {
                        view! { <button type="button" class="chip-duracion" class:activo=move || dias.get() == d data-dias=d on:click=move |_| elegir_chip(d)>{t}</button> }
                    }).collect_view()}
                </div>
                <small class="tenue" style="margin-top:4px">"Mínimo: 1 semana."</small>
            </div>
            <div class="fila-campos">
                <div class="campo"><span>"Desde"</span><div class="inact-desde">{hoy_txt}</div></div>
                <div class="campo"><span>"Día de regreso "<small class="tenue">"(el día que volvés a estar activo)"</small></span>
                    <div node_ref=caja_regreso>
                        <SelectorFecha valor=regreso min=Some(iso(hoy + Duration::days(MIN_DIAS))) max=Some(iso(hoy + Duration::days(MAX_DIAS)))/>
                    </div>
                </div>
            </div>
            <label class="campo"><span>"Motivo"</span>
                <textarea name="motivo" required minlength="5" maxlength="1000" style="min-height:80px" placeholder="Contá brevemente por qué vas a estar inactivo…"
                    prop:value=move || motivo.get() on:input=move |e| motivo.set(valor(&e))></textarea></label>
            <div class="vista-previa" id="resumen-inact">{resumen}</div>
            <div class="campo informe-inact"><span>"Informe para Discord"</span>
                <pre class="informe-texto" class:tenue=move || !listo() id="informe-inact">{texto_informe}</pre>
                <button type="button" class="btn btn-ancho" id="btn-informe-inact" disabled=move || !listo() on:click=copiar>{move || if canal.get().is_some() { "📋 Copiar el informe y abrir el canal de Discord" } else { "📋 Copiar el informe" }}</button>
                <small class="tenue" style="margin-top:4px">{move || if canal.get().is_some() { "Se copia el informe y se abre el canal de inactividades: pegalo ahí (Ctrl+V) y mandalo." } else { "Se copia el informe: pegalo en el canal de inactividades de Discord (Ctrl+V) y mandalo." }}</small>
            </div>
            <label class="campo"><span>"Link de tu mensaje en Discord"</span>
                <input name="link" type="url" required class="mono" placeholder="https://discord.com/channels/…" node_ref=input_link
                    prop:value=move || link.get() on:input=move |e| link.set(valor(&e))/>
                <small class="tenue" style="margin-top:4px">"Después de mandar el informe, en Discord hacé clic derecho en tu mensaje → "<strong>"Copiar enlace del mensaje"</strong>" y pegalo acá."</small>
            </label>
            <button class="btn primario btn-ancho" id="btn-enviar-inact" disabled=move || enviando.get()>"Enviar aviso de inactividad"</button>
        </form>
    }
}

// ------------------------------------------------------------------ inactividades (Comandancia)

struct DatosCmd {
    activas: Vec<Inactividad>,
    anuladas: Vec<Inactividad>,
}

async fn cargar_cmd(hoy: &str) -> Result<DatosCmd, Error> {
    let (a, n) = futures::join!(
        de("inactividades")
            .select("*")
            .eq("cancelada", false)
            .eq("anulada", false)
            .gte("hasta", hoy)
            .order("hasta", true)
            .order("id", true)
            .todos::<Inactividad>(),
        de("inactividades").select("*").eq("anulada", true).order("anulada_en", false).order("id", false).limit(15).get::<Inactividad>()
    );
    Ok(DatosCmd { activas: a?, anuladas: n? })
}

/// Todos los avisos en curso y programados, con su detalle. Comandancia los puede anular: un aviso anulado no cuenta en ningún
/// lado (ni planillas ni Revisión de actividad).
#[component]
pub fn Inactividades(ruta: Ruta) -> impl IntoView {
    let _ = ruta;
    let estado_carga: RwSignal<Option<Result<(), String>>> = RwSignal::new(None);
    let activas: RwSignal<Vec<Inactividad>> = RwSignal::new(vec![]);
    let anuladas: RwSignal<Vec<Inactividad>> = RwSignal::new(vec![]);
    let personas: RwSignal<HashMap<i64, Miembro>> = RwSignal::new(HashMap::new());
    let filtro = RwSignal::new(String::new());
    let anulando: RwSignal<Option<i64>> = RwSignal::new(None);

    let recargar = move || {
        spawn_local(async move {
            let hoy = iso(util::hoy());
            match cargar_cmd(&hoy).await {
                Ok(d) => {
                    activas.try_set(d.activas);
                    anuladas.try_set(d.anuladas);
                }
                Err(e) => fallo(&e),
            }
        });
    };
    spawn_local(async move {
        let hoy = iso(util::hoy());
        let (d, p) = futures::join!(cargar_cmd(&hoy), api::listar_personas());
        match (d, p) {
            (Ok(d), Ok(p)) => {
                activas.try_set(d.activas);
                anuladas.try_set(d.anuladas);
                personas.try_set(p.into_iter().map(|m| (m.id, m)).collect());
                estado_carga.try_set(Some(Ok(())));
            }
            (Err(e), _) | (_, Err(e)) => {
                fallo(&e);
                estado_carga.try_set(Some(Err(e.mensaje)));
            }
        }
    });
    suscribir_vista(&["inactividades"], recargar);

    let nombre = move |id: i64| personas.with(|p| p.get(&id).map(|m| format!("{} {}", m.grado(), m.nombre)).unwrap_or_else(|| format!("#{id}")));
    let anular = move |x: Inactividad| {
        spawn_local(async move {
            let msg = format!(
                "Se anula {} de {} (del {} al {}). Deja de aparecer en todas las tablas, como si no se hubiera declarado.",
                nombre_tipo(&x.tipo).to_lowercase(),
                nombre(x.miembro_id),
                fecha_corta_str(&x.desde),
                fecha_corta_str(&x.hasta)
            );
            if !confirmar("Anular inactividad", &msg, "Anular").await {
                return;
            }
            anulando.try_set(Some(x.id));
            match rpc::<serde_json::Value>("anular_inactividad", json!({ "p_id": x.id })).await {
                Ok(_) => {
                    aviso("Inactividad anulada.");
                    recargar();
                }
                Err(e) => fallo(&e),
            }
            anulando.try_set(None);
        });
    };

    // Activas: en curso primero, después por "hasta".
    let ordenadas = move || {
        let hoy = iso(util::hoy());
        let mut l: Vec<Inactividad> = activas.get().into_iter().filter(|x| !x.cancelada && !x.anulada && x.hasta >= hoy).collect();
        l.sort_by(|a, b| (a.desde > hoy).cmp(&(b.desde > hoy)).then(a.hasta.cmp(&b.hasta)));
        l
    };
    let resumen = move || {
        let hoy = iso(util::hoy());
        let l = ordenadas();
        let en_curso = l.iter().filter(|x| x.desde <= hoy).count() as i64;
        let prog = l.len() as i64 - en_curso;
        view! {
            <span class="chip"><b>{en_curso}</b>" en curso"</span>
            <span class="chip"><b>{prog}</b>{format!(" programada{}", if prog == 1 { "" } else { "s" })}</span>
        }
    };
    let grilla = move || {
        let hoy_d = util::hoy();
        let hoy = iso(hoy_d);
        let l = ordenadas();
        let q = util::para_buscar(filtro.get().trim());
        let vis: Vec<Inactividad> = l.iter().filter(|x| q.is_empty() || util::para_buscar(&nombre(x.miembro_id)).contains(&q)).cloned().collect();
        if vis.is_empty() {
            let t = if l.is_empty() { "No hay inactividades en curso ni programadas." } else { "Nadie coincide con la búsqueda." };
            return view! { <div class="vacio">{t}</div> }.into_any();
        }
        vis.into_iter()
            .map(|x| {
                let (txt, clase) = estado(&x, &hoy);
                let m = personas.with(|p| p.get(&x.miembro_id).cloned());
                let sub = m
                    .as_ref()
                    .map(|m| format!("{}{}", config::titulo_categoria(&m.categoria), if m.es_elite() { format!(" · {}", m.elite()) } else { String::new() }))
                    .unwrap_or_default();
                let cuanto = if txt == "En curso" {
                    let n = parse_fecha(&x.hasta).map(|h| dias_entre(hoy_d, h)).unwrap_or(0);
                    format!("queda{} {}", if n == 1 { "" } else { "n" }, plural(n, "día", "días"))
                } else {
                    let n = parse_fecha(&x.desde).map(|d| dias_entre(hoy_d, d) - 1).unwrap_or(0);
                    format!("empieza en {}", plural(n, "día", "días"))
                };
                let color = if x.tipo == "total" { "var(--peligro)" } else { "#facc15" };
                let id = x.id;
                let x2 = x.clone();
                view! {
                    <article class="tarjeta inact-card" style=format!("--c:{color}")>
                        <header class="inact-card-cab">
                            <div><a class="link-perfil inact-card-nombre" href=format!("#/perfil?id={}", x.miembro_id)>{nombre(x.miembro_id)}</a>
                                <small class="tenue">{sub}</small></div>
                            <span class=format!("etiqueta estado-inact {clase}")>{txt}</span>
                        </header>
                        <div class="inact-card-tipo"><strong>{nombre_tipo(&x.tipo)}</strong><span class="tenue">{cuanto}</span></div>
                        <div class="detalle-inact-datos">
                            <div><span class="dato-etiqueta">"Desde"</span><div>{fecha_corta_str(&x.desde)}</div></div>
                            <div><span class="dato-etiqueta">"Hasta"</span><div>{fecha_corta_str(&x.hasta)}</div></div>
                            <div><span class="dato-etiqueta">"Duración"</span><div>{plural(dias_entre_str(&x.desde, &x.hasta), "día", "días")}</div></div>
                            <div><span class="dato-etiqueta">"Informada el"</span><div>{util::fecha_hora_corta(&x.creado_en)}</div></div>
                        </div>
                        <span class="dato-etiqueta">"Motivo"</span>
                        <p class="detalle-inact-motivo">{x.motivo.clone()}</p>
                        <footer class="inact-card-pie">
                            <a class="btn chico" href=link_seguro(&x.link) target="_blank" rel="noopener noreferrer">"Ver aviso en Discord ↗"</a>
                            <button class="btn chico peligro" disabled=move || anulando.get() == Some(id) on:click=move |_| anular(x2.clone())>"Anular"</button>
                        </footer>
                    </article>
                }
            })
            .collect_view()
            .into_any()
    };
    let lista_anuladas = move || {
        anuladas
            .get()
            .into_iter()
            .map(|x| {
                let cuando = x.anulada_en.as_deref().map(util::fecha_hora_corta).filter(|s| !s.is_empty()).unwrap_or_else(|| "—".into());
                view! {
                    <div class="inact-anulada">
                        <a class="link-perfil" href=format!("#/perfil?id={}", x.miembro_id)>{nombre(x.miembro_id)}</a>
                        <span>{format!("{} · {} al {}", nombre_tipo(&x.tipo), fecha_corta_str(&x.desde), fecha_corta_str(&x.hasta))}</span>
                        <span class="tenue">{format!("Anulada el {cuando}")}</span>
                        <a class="btn-link" href=link_seguro(&x.link) target="_blank" rel="noopener noreferrer">"Aviso ↗"</a>
                    </div>
                }
            })
            .collect_view()
    };

    move || match estado_carga.get() {
        None => view! { <Vacio texto="Cargando…"/> }.into_any(),
        Some(Err(m)) => view! { <Vacio texto=format!("No se pudo cargar: {m}")/> }.into_any(),
        Some(Ok(())) => view! {
            <div class="inact-cmd-cab">
                <div class="inact-cmd-resumen" id="inact-resumen">{resumen}</div>
                <input class="entrada" id="inact-buscar" type="search" placeholder="Buscar por nombre o rango…" autocomplete="off" style="max-width:280px"
                    prop:value=move || filtro.get() on:input=move |e| filtro.set(valor(&e))/>
            </div>
            <div class="inact-cmd-grid" id="inact-activas">{grilla}</div>
            <section class="tarjeta perfil-bloque" id="inact-bloque-anuladas" hidden=move || anuladas.with(|a| a.is_empty())>
                <header class="perfil-bloque-cab"><div><h3>"Anuladas"</h3><p class="tenue">"No cuentan en ninguna tabla. Se muestran solo para control."</p></div></header>
                <div id="inact-anuladas">{lista_anuladas}</div>
            </section>
        }
        .into_any(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn informe_y_tiempo() {
        assert_eq!(tiempo(7), "1 semana");
        assert_eq!(tiempo(30), "1 mes");
        assert_eq!(tiempo(60), "2 meses");
        assert_eq!(tiempo(10), "10 días");
        let d = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        let h = NaiveDate::from_ymd_opt(2026, 12, 27).unwrap();
        assert_eq!(
            informe("total", d, h, "  me voy \n\n de viaje "),
            "__**Informo inactividad:**__\n> __Tiempo:__ 1 semana (21/12 al 27/12)\n> __Razón:__ me voy de viaje"
        );
    }
}
