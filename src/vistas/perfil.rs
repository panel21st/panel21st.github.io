//! Mi perfil / perfil de un miembro, y la configuración de la propia cuenta.
//!
//! Mejoras respecto del original (spec B §14):
//! - No baja todas las personas ni todo el historial: trae el miembro por id, las celdas y actividades SOLO del mes
//!   que se mira (con caché por mes) y los nombres de quienes aparecen en esas actividades.
//! - Fechas ("mes actual", minutos para anular) en hora del servidor.
//! - El link del informe solo se dibuja si es `https://` (defensa en profundidad contra `javascript:`).
//! - La confirmación de "Cerrar sesión en todos lados" se apila sobre el modal de Configuración (no lo destruye).
//! - El reloj de "Anular (quedan N min)" se apaga solo al salir de la vista o cuando ya no queda nada para anular.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use chrono::Datelike;
use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use wasm_bindgen::JsCast;

use crate::config::{self, nombre_elite, nombre_rango, titulo_categoria, MINUTOS_ANULAR, NOMBRE_SITIO};
use crate::estado::{self, app, Ruta};
use crate::modelos::{Actividad, Miembro, Registro, TipoActividad};
use crate::sb::rest::de;
use crate::sb::Error;
use crate::shell::ChipDiscord;
use crate::ui::retrato::{modelos_de, retrato_de};
use crate::ui::{abrir_modal, aviso, aviso_error, confirmar, fallo, Vacio};
use crate::util::{self, fecha_corta_str, fecha_hora_corta, formato_num, mover_mes, nombre_mes, numero, parse_fecha, plural};
use crate::vistas::inicio::nombre_especializacion;

const TXT_SIN_PERMISO_PERFIL: &str = "No posees los permisos suficientes para acceder a este perfil.";

// ------------------------------------------------------------------ interceptor de links a perfiles

thread_local! {
    /// (perfil, momento, id → categoría) para decidir rápido si se puede abrir un perfil.
    static CACHE_PERMISO: RefCell<Option<(String, f64, Rc<HashMap<i64, String>>)>> = const { RefCell::new(None) };
    static CARGANDO_PERMISO: Cell<bool> = const { Cell::new(false) };
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct IdCategoria {
    id: i64,
    categoria: String,
}

async fn categorias_personas() -> Option<Rc<HashMap<i64, String>>> {
    let yo = app().mi_perfil_id();
    if let Some((p, t, m)) = CACHE_PERMISO.with(|c| c.borrow().clone()) {
        if p == yo && js_sys::Date::now() - t < 5.0 * 60_000.0 {
            return Some(m);
        }
    }
    CARGANDO_PERMISO.with(|c| c.set(true));
    let (m, t) = futures::join!(
        de("miembros").select("id,categoria").order("id", true).todos::<IdCategoria>(),
        de("tropas").select("id,categoria").order("id", true).todos::<IdCategoria>()
    );
    CARGANDO_PERMISO.with(|c| c.set(false));
    let mut mapa: HashMap<i64, String> = m.ok()?.into_iter().map(|x| (x.id, x.categoria)).collect();
    mapa.extend(t.unwrap_or_default().into_iter().map(|x| (x.id, x.categoria)));
    let mapa = Rc::new(mapa);
    CACHE_PERMISO.with(|c| *c.borrow_mut() = Some((yo, js_sys::Date::now(), mapa.clone())));
    Some(mapa)
}

fn link_perfil(e: &web_sys::Event) -> Option<String> {
    let el = e.target()?.dyn_into::<web_sys::Element>().ok()?;
    let a = el.closest(r##"a[href^="#/perfil?"]"##).ok()??;
    a.get_attribute("href")
}

/// Rango < 6: los clics a perfiles que no puede ver no navegan; solo sale el aviso. Se desinstala solo al desmontar.
pub fn instalar_interceptor_perfiles() {
    let restringido = || {
        let a = app();
        a.perfil.with_untracked(|p| p.is_some()) && !a.es_admin() && a.mi_rango() < 6
    };
    let h1 = window_event_listener(ev::click, move |e: web_sys::MouseEvent| {
        if e.ctrl_key() || e.meta_key() || e.shift_key() || e.button() != 0 || !restringido() {
            return;
        }
        let Some(href) = link_perfil(&e) else { return };
        let id: Option<i64> = href.split_once('?').and_then(|(_, q)| q.split('&').find_map(|p| p.strip_prefix("id=")).and_then(|v| v.parse().ok()));
        let Some(id) = id else { return };
        if Some(id) == app().mi_miembro_id() {
            return;
        }
        e.prevent_default();
        spawn_local(async move {
            let cat = categorias_personas().await.and_then(|m| m.get(&id).cloned());
            if let Some(categoria) = cat {
                let m = Miembro { id, categoria, ..Default::default() };
                if !app().puede_ver_perfil(&m) {
                    aviso_error(TXT_SIN_PERMISO_PERFIL);
                    return;
                }
            }
            util::ir_a(&href);
        });
    });
    // Al pasar el mouse por un link a un perfil ya se trae la lista, así el clic responde al instante.
    let h2 = window_event_listener(ev::pointerover, move |e: web_sys::PointerEvent| {
        if restringido() && !CARGANDO_PERMISO.with(|c| c.get()) && link_perfil(&e).is_some() {
            spawn_local(async {
                let _ = categorias_personas().await;
            });
        }
    });
    on_cleanup(move || {
        h1.remove();
        h2.remove();
    });
}

// ------------------------------------------------------------------ resumen del mes

type Cols = &'static [(&'static str, &'static [&'static str])];

struct Ctx {
    cats: HashSet<String>,
    cmd: bool,
    elite: bool,
    bu: bool,
}

struct Item {
    titulo: &'static str,
    color: &'static str,
    cols: Cols,
    /// La misma actividad anotada en dos planillas: se cuenta una vez (el mayor de los grupos).
    maximo: &'static [Cols],
    si: Option<fn(&Ctx, f64) -> bool>,
}

struct Grupo {
    id: &'static str,
    titulo: &'static str,
    ayuda: &'static str,
    total: Option<&'static str>,
    items: &'static [Item],
}

const fn item(titulo: &'static str, color: &'static str, cols: Cols, maximo: &'static [Cols], si: Option<fn(&Ctx, f64) -> bool>) -> Item {
    Item { titulo, color, cols, maximo, si }
}

fn con_bu(x: &Ctx, n: f64) -> bool {
    x.bu || n > 0.0
}

// Nota (spec B §14.1.13): `cabos/soldados ents/caps`, `bu.cap_ent` y `elites.misiones` ya no existen en las planillas
// actuales; se conservan solo para mostrar bien los datos históricos importados de los Excel.
const GRUPOS_PERFIL: [Grupo; 2] = [
    Grupo {
        id: "actividad",
        titulo: "Actividad del mes",
        ayuda: "Como realizador. Esto es lo que suma a la actividad total.",
        total: Some("Actividad total"),
        items: &[
            item("Entrenamientos 21st", "#c026d3", &[("oficiales", &["ents_21"]), ("suboficiales", &["ents_21"]), ("cabos", &["ents"]), ("soldados", &["ents"])], &[], None),
            item(
                "Capacitaciones",
                "#38bdf8",
                &[("bu", &["cap_ent"]), ("cabos", &["caps"]), ("soldados", &["caps"])],
                &[&[("oficiales", &["ents_esp"]), ("suboficiales", &["ents_esp"])], &[("elites", &["n_cap"])]],
                None,
            ),
            item("Roles de PJ", "#e879f9", &[("oficiales", &["roles_pj"]), ("suboficiales", &["roles_pj"]), ("cabos", &["roles_pj"]), ("soldados", &["roles_pj"])], &[], None),
            item("Miniroles", "#facc15", &[("oficiales", &["minirol"]), ("suboficiales", &["minirol"])], &[], None),
            item(
                "Organización Try BU",
                "#7c3aed",
                &[],
                &[&[("oficiales", &["try_bu"])], &[("bu", &["try_org"])]],
                Some(|x, n| x.cats.contains("oficiales") || con_bu(x, n)),
            ),
            item(
                "Entrenamientos BU",
                "#a78bfa",
                &[],
                &[&[("oficiales", &["ents_bu"]), ("suboficiales", &["ents_bu"])], &[("bu", &["ent_bu_ent"])]],
                Some(|x, n| x.cats.contains("oficiales") || x.cats.contains("suboficiales") || con_bu(x, n)),
            ),
        ],
    },
    Grupo {
        id: "extra",
        titulo: "Actividad extra",
        ayuda: "No suma a la actividad total.",
        total: None,
        items: &[
            item("Trys de la legión", "#94a3b8", &[("oficiales", &["try_21"]), ("suboficiales", &["try_21"])], &[], None),
            item(
                "Trys de especialización",
                "#38bdf8",
                &[],
                &[&[("oficiales", &["try_esp"]), ("suboficiales", &["try_esp"])], &[("elites", &["n_trys"])]],
                Some(|x, n| x.elite || x.cmd || n > 0.0),
            ),
            item("Misiones", "#facc15", &[("bu", &["misiones"]), ("elites", &["misiones"])], &[], Some(|x, n| x.bu || x.elite || n > 0.0)),
            item("Participación en ent. BU", "#a78bfa", &[("bu", &["ent_bu_part"])], &[], Some(con_bu)),
            item("Ayudas en Try BU", "#7c3aed", &[("bu", &["try_ayuda"])], &[], Some(con_bu)),
        ],
    },
];

/// Celdas de una hoja (planilla + período) del mes.
#[derive(Clone, Debug, Default, PartialEq)]
struct Hoja {
    categoria: String,
    vals: HashMap<String, String>,
}

fn suma(hojas: &[Hoja], cols: Cols) -> f64 {
    hojas
        .iter()
        .map(|h| {
            cols.iter()
                .filter(|(c, _)| *c == h.categoria)
                .flat_map(|(_, cs)| cs.iter())
                .map(|c| h.vals.get(*c).map(|v| numero(v)).unwrap_or(0.0))
                .sum::<f64>()
        })
        .sum()
}

fn total_de(t: &Item, hojas: &[Hoja]) -> f64 {
    let mut total = suma(hojas, t.cols);
    if !t.maximo.is_empty() {
        total += t.maximo.iter().map(|g| suma(hojas, g)).fold(f64::MIN, f64::max);
    }
    total
}

#[derive(Clone, Debug, Default, PartialEq)]
struct DatosMes {
    hojas: Vec<Hoja>,
    actividades: Vec<Actividad>,
}

/// Celdas y actividades del miembro en un mes, y los nombres de quienes aparecen.
async fn cargar_mes(id: i64, anio: i32, mes: u32, nombres: RwSignal<HashMap<i64, String>>) -> Result<DatosMes, Error> {
    let (ini, fin) = util::limites_mes(anio, mes);
    let (regs, acts) = futures::join!(
        de("registros")
            .select("id,categoria,anio,mes,periodo,columna,valor")
            .eq("miembro_id", id)
            .eq("anio", anio)
            .eq("mes", mes)
            .order("id", true)
            .todos::<Registro>(),
        de("actividades")
            .select("*")
            .contiene("participantes", &[id])
            .gte("fecha", util::iso(ini))
            .lte("fecha", util::iso(fin))
            .order("fecha", false)
            .order("creado_en", false)
            .todos::<Actividad>()
    );
    let (regs, acts) = (regs?, acts?);
    // Agrupar por hoja (planilla + período). Los períodos de Soldados/Cabos cuentan en el mes en que empiezan.
    let mut hojas: Vec<(String, Hoja)> = vec![];
    for r in regs {
        let Some(v) = r.valor.filter(|v| !v.is_empty()) else { continue };
        let k = format!("{}|{}", r.categoria, r.periodo);
        match hojas.iter_mut().find(|(x, _)| *x == k) {
            Some((_, h)) => {
                h.vals.insert(r.columna, v);
            }
            None => hojas.push((k, Hoja { categoria: r.categoria, vals: HashMap::from([(r.columna, v)]) })),
        }
    }
    // Nombres que falten (otros participantes y autores).
    let faltan: Vec<i64> = {
        let conocidos = nombres.try_get_untracked().unwrap_or_default();
        let mut v: Vec<i64> = acts.iter().flat_map(|a| a.participantes.iter().copied().chain(a.autor_miembro)).filter(|x| !conocidos.contains_key(x)).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    if !faltan.is_empty() {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct N {
            id: i64,
            grado: Option<String>,
            nombre: String,
        }
        let (m, t) = futures::join!(
            de("miembros").select("id,grado,nombre").en("id", &faltan).get::<N>(),
            de("tropas").select("id,grado,nombre").en("id", &faltan).get::<N>()
        );
        let nuevos: Vec<N> = m.unwrap_or_default().into_iter().chain(t.unwrap_or_default()).collect();
        nombres.try_update(|mapa| {
            for n in nuevos {
                mapa.insert(n.id, format!("{} {}", n.grado.unwrap_or_default(), n.nombre).trim().to_string());
            }
        });
    }
    // Orden fijo: el de las planillas (para elegir siempre la misma hoja del requisito).
    let mut hojas: Vec<Hoja> = hojas.into_iter().map(|(_, h)| h).collect();
    hojas.sort_by_key(|h| config::PLANILLAS.iter().position(|p| p.id == h.categoria).unwrap_or(usize::MAX));
    Ok(DatosMes { hojas, actividades: acts })
}

// ------------------------------------------------------------------ vista

#[derive(Clone)]
struct Base {
    miembro: Miembro,
    ids_bu: Arc<HashSet<i64>>,
    tipos: Arc<HashMap<String, String>>,
    cuenta: Option<String>,
}

async fn cargar_base(id: i64) -> Result<Option<Base>, Error> {
    let es_admin = app().es_admin();
    let (m, t, tipos, ids_bu, cuenta) = futures::join!(
        de("miembros").select("*").eq("id", id).uno::<Miembro>(),
        de("tropas").select("*").eq("id", id).uno::<Miembro>(),
        de("tipos_actividad").select("id,nombre").order("orden", true).get::<TipoActividad>(),
        estado::ids_bu(),
        async {
            if es_admin {
                de("perfiles").select("id,nombre").eq("miembro_id", id).uno::<serde_json::Value>().await.ok().flatten()
            } else {
                None
            }
        }
    );
    let m = match m? {
        Some(m) => Some(m),
        None => t.unwrap_or(None).map(|mut x| {
            x.tropa = true;
            x
        }),
    };
    let Some(m) = m else { return Ok(None) };
    Ok(Some(Base {
        miembro: m,
        ids_bu,
        tipos: Arc::new(tipos.unwrap_or_default().into_iter().map(|t| (t.id, t.nombre)).collect()),
        cuenta: cuenta.and_then(|c| c.get("nombre").and_then(|n| n.as_str()).map(String::from)),
    }))
}

/// Cambia el texto del título de la barra sin pisar el nodo que maneja el shell.
fn poner_titulo(t: &str) {
    if let Some(n) = util::window().document().and_then(|d| d.get_element_by_id("titulo-seccion")).and_then(|h| h.first_child()) {
        n.set_node_value(Some(t));
    }
}

#[component]
pub fn Perfil(ruta: Ruta) -> impl IntoView {
    let a = app();
    let id = ruta.param("id").and_then(|x| x.trim().parse::<i64>().ok()).or_else(|| a.mi_miembro_id());
    let Some(id) = id else {
        return view! {
            <div class="vacio">
                "Tu cuenta todavía no está vinculada a un miembro de la legión."<br/>
                "Pedile a un administrador que la vincule en "<strong>"Usuarios y rangos"</strong>", o entrá a "
                <a href="#/miembros">"Miembros de la legión"</a>" y tocá el nombre de alguien para ver su perfil."
            </div>
        }
        .into_any();
    };
    let base = RwSignal::new(None::<Result<Option<Base>, Error>>);
    spawn_local(async move {
        let r = cargar_base(id).await;
        base.try_set(Some(r));
    });
    (move || match base.get() {
        None => view! { <Vacio texto="Cargando…"/> }.into_any(),
        Some(Err(e)) => {
            fallo(&e);
            view! { <Vacio texto="No se pudo cargar el perfil."/> }.into_any()
        }
        Some(Ok(None)) => view! { <Vacio texto="Ese miembro no existe o fue borrado."/> }.into_any(),
        Some(Ok(Some(b))) => {
            if !app().puede_ver_perfil(&b.miembro) {
                return view! {
                    <div class="sin-acceso tarjeta"><h2>"Sin permisos"</h2><p>{TXT_SIN_PERMISO_PERFIL}</p>
                        <a class="btn" href="#/perfil">"Ir a mi perfil"</a></div>
                }
                .into_any();
            }
            view! { <PerfilMiembro base=b/> }.into_any()
        }
    })
    .into_any()
}

#[component]
fn PerfilMiembro(base: Base) -> impl IntoView {
    let a = app();
    let Base { miembro, ids_bu, tipos, cuenta } = base;
    let m0 = miembro.clone();
    let miembro = RwSignal::new(miembro);
    let id = m0.id;
    let propio = Some(id) == a.mi_miembro_id();
    let nombre_completo = format!("{} {}", m0.grado(), m0.nombre);
    poner_titulo(&format!("Perfil · {nombre_completo}"));
    if let Some(d) = util::window().document() {
        d.set_title(&format!("{nombre_completo} · {NOMBRE_SITIO}"));
    }

    // ---------- mes elegido y datos por mes (con caché)
    let hoy = util::hoy();
    let sel = RwSignal::new((hoy.year(), hoy.month()));
    let cache = RwSignal::new(HashMap::<(i32, u32), DatosMes>::new());
    let nombres = RwSignal::new(HashMap::<i64, String>::from([(id, nombre_completo.clone())]));
    let cargar = move |k: (i32, u32)| {
        spawn_local(async move {
            match cargar_mes(id, k.0, k.1, nombres).await {
                Ok(d) => {
                    cache.try_update(|c| c.insert(k, d));
                }
                Err(e) => fallo(&e),
            }
        })
    };
    Effect::new(move |_| {
        let k = sel.get();
        if !cache.with_untracked(|c| c.contains_key(&k)) {
            cargar(k);
        }
    });
    let datos = Memo::new(move |_| cache.with(|c| c.get(&sel.get()).cloned()));

    // ---------- reloj de "Anular": cada 20 s mientras quede alguna anulable
    let tick = RwSignal::new(0u32);
    let reloj_activo = StoredValue::new(false);
    let mi_perfil = a.mi_perfil_id();
    let minutos_para_anular = {
        let mi_perfil = mi_perfil.clone();
        move |x: &Actividad| -> f64 {
            if x.anulada || x.autor_perfil.as_deref() != Some(mi_perfil.as_str()) {
                return 0.0;
            }
            (MINUTOS_ANULAR as f64 - util::minutos_desde(&x.creado_en)).max(0.0)
        }
    };
    let hay_anulables = {
        let f = minutos_para_anular.clone();
        move || cache.with(|c| c.values().flat_map(|d| d.actividades.iter()).any(|x| f(x) > 0.0))
    };
    Effect::new(move |_| {
        if hay_anulables() && !reloj_activo.get_value() {
            reloj_activo.set_value(true);
            let seguir = hay_anulables.clone();
            spawn_local(async move {
                loop {
                    gloo_timers::future::TimeoutFuture::new(20_000).await;
                    // La vista ya no existe: se corta.
                    if tick.try_update(|t| *t += 1).is_none() {
                        return;
                    }
                    if !seguir() {
                        reloj_activo.try_set_value(false);
                        return;
                    }
                }
            });
        }
    });

    // ---------- hero
    let hero = {
        let ids = ids_bu.clone();
        let m = m0.clone();
        let en_bu = ids.contains(&m.id);
        let elite = nombre_elite(m.elite());
        let sobre = format!(
            "{}{}{}",
            titulo_categoria(&m.categoria),
            elite.map(|e| format!(" · {e}")).unwrap_or_default(),
            if en_bu { " · Blackout Unit" } else { "" }
        );
        let ingreso = m.fecha_ingreso.as_deref().and_then(parse_fecha);
        let antes = m.nombres_anteriores.clone();
        let dato = |titulo: String, valor: AnyView, extra: Option<AnyView>| {
            view! { <div class="perfil-meta-item"><span class="dato-etiqueta">{titulo}</span><strong>{valor}</strong>{extra}</div> }
        };
        let ids2 = ids.clone();
        let foto = move || {
            let r = retrato_de(&miembro.get(), &ids2);
            view! { <div class=format!("perfil-avatar con-retrato {}", r.clave) id="perfil-retrato"><img src=r.src alt=""/></div> }
        };
        let ids3 = ids.clone();
        let abrir_cfg = move |_| abrir_config(miembro, ids3.clone());
        view! {
            <section class="perfil-hero tarjeta">
                {foto}
                <div class="perfil-principal">
                    <div class="perfil-sobre">{sobre}</div>
                    <h2 class="perfil-nombre">{format!("{} {}", m.grado(), m.nombre)}" "
                        {m.tiene_iconico().then(|| view! { <span class="etiqueta admin" title="Nombre icónico">{m.nombre_iconico.clone().unwrap_or_default()}</span>" " })}
                        {elite.map(|e| view! { <span class="etiqueta admin" title=e>{m.elite().to_string()}</span>" " })}
                        {en_bu.then(|| view! { <span class="etiqueta bu" title="Miembro de la Blackout Unit">"BU"</span> })}
                    </h2>
                    <div class="perfil-meta">
                        {m.discord_id.clone().filter(|d| !d.is_empty()).map(|d| dato("Discord".into(), view! { <span class="mono">{d}</span> }.into_any(), None))}
                        {ingreso.map(|f| dato("Ingreso".into(), util::fecha_corta(f).into_any(), Some(view! { <small>{util::antiguedad(f)}</small> }.into_any())))}
                        {(!antes.is_empty()).then(|| dato(
                            if antes.len() == 1 { "Nombre anterior".into() } else { "Nombres anteriores".into() },
                            antes.join(", ").into_any(),
                            None,
                        ))}
                        {cuenta.clone().filter(|_| !propio).map(|c| dato("Cuenta vinculada".into(), c.into_any(), None))}
                    </div>
                </div>
                <div class="perfil-acciones">
                    {propio.then(|| view! { <button class="btn" id="btn-config-perfil" on:click=abrir_cfg><span aria-hidden="true">"⚙"</span>" Configuración"</button> })}
                    {(app().mi_rango() >= 6).then(|| view! { <a class="btn chico" href="#/miembros">"← Miembros"</a> })}
                </div>
            </section>
        }
    };

    // ---------- resumen del mes
    let nombre_sel = move || {
        let (y, m) = sel.get();
        format!("{} {y}", nombre_mes(m))
    };
    let mover = move |d: i32| sel.update(|(y, m)| (*y, *m) = mover_mes(*y, *m, d));
    let ids_tot = ids_bu.clone();
    let totales = move || {
        let Some(d) = datos.get() else { return view! { <Vacio texto="Cargando…"/> }.into_any() };
        let m = miembro.get_untracked();
        let (y, mes) = sel.get();
        let h = util::hoy();
        let cats: HashSet<String> = d.hojas.iter().map(|h| h.categoria.clone()).collect();
        let ctx = Ctx {
            cmd: m.categoria == "comandantes",
            elite: m.es_elite() || cats.contains("elites"),
            bu: cats.contains("bu") || (y == h.year() && mes == h.month() && ids_tot.contains(&m.id)),
            cats,
        };
        let stat = |titulo: &str, n: f64, color: &str, clase: &str| {
            view! {
                <div class=format!("perfil-stat {clase} {}", if n != 0.0 { "" } else { "cero" }) style=format!("--c:{color}")>
                    <span class="perfil-stat-n">{formato_num(n)}</span><span class="perfil-stat-t">{titulo.to_string()}</span>
                </div>
            }
        };
        GRUPOS_PERFIL
            .iter()
            .map(|g| {
                let items: Vec<(&Item, f64)> = g.items.iter().map(|t| (t, total_de(t, &d.hojas))).filter(|(t, n)| t.si.map(|f| f(&ctx, *n)).unwrap_or(true)).collect();
                let total = g.total.map(|t| stat(t, items.iter().map(|(_, n)| n).sum(), "var(--acento)", "destacado"));
                view! {
                    <div class=format!("perfil-grupo perfil-grupo-{}", g.id)>
                        <div class="perfil-grupo-cab"><h4>{g.titulo}</h4><small>{g.ayuda}</small></div>
                        <div class="perfil-totales">{total}{items.iter().map(|(t, n)| stat(t.titulo, *n, t.color, "")).collect_view()}</div>
                    </div>
                }
            })
            .collect_view()
            .into_any()
    };
    let requisito = move || {
        let d = datos.get()?;
        let m = miembro.get_untracked();
        d.hojas.iter().find_map(|h| {
            let p = config::planilla(&h.categoria)?;
            p.columnas.iter().any(|c| c.clave == "requisitos").then_some(())?;
            let v = |c: &str| h.vals.get(c).map(|x| numero(x)).unwrap_or(0.0);
            match config::calcular(p.id, "requisitos", &v, m.grado(), &m.categoria, m.elite()) {
                Some(config::ValorCalc::Texto(t)) if !t.is_empty() => Some((p.titulo, t)),
                _ => None,
            }
        })
        .map(|(t, r)| view! { {format!("Requisito del mes en {t}: ")}<strong>{r}</strong> }.into_any())
        .or_else(|| Some("Totales de las tablas del mes.".into_any()))
    };

    // ---------- actividades
    let tipo_nombre = {
        let t = tipos.clone();
        move |id: &str| t.get(id).cloned().unwrap_or_else(|| id.to_string())
    };
    let anular = {
        let tipo_nombre = tipo_nombre.clone();
        move |x: Actividad| {
            let tipo = tipo_nombre(&x.tipo);
            spawn_local(async move {
                let n = x.participantes.len() as i64;
                let txt = format!(
                    "Se va a anular \"{tipo}\" del {} y se descuenta de las tablas de {} participante{}.",
                    fecha_corta_str(&x.fecha),
                    n,
                    if n == 1 { "" } else { "s" }
                );
                if !confirmar("Anular actividad", &txt, "Anular").await {
                    return;
                }
                match crate::api::anular_actividad(x.id).await {
                    Ok(()) => {
                        aviso("Actividad anulada y descontada.");
                        if let Some(k) = sel.try_get_untracked() {
                            cache.try_update(|c| c.remove(&k));
                            cargar(k);
                        }
                    }
                    Err(e) => fallo(&e),
                }
            });
        }
    };
    let fila = {
        let tipo_nombre = tipo_nombre.clone();
        let minutos = minutos_para_anular.clone();
        move |x: Actividad| {
            let otros: Vec<i64> = x.participantes.iter().copied().filter(|p| *p != id).collect();
            let cuando = if x.anulada { x.anulada_en.clone() } else { Some(x.creado_en.clone()) };
            let etiqueta = move |p: i64| nombres.with(|n| n.get(&p).cloned()).unwrap_or_else(|| format!("#{p}"));
            let link_p = move |p: i64| view! { <a class="link-perfil" href=format!("#/perfil?id={p}")>{move || etiqueta(p)}</a> };
            let con = if otros.is_empty() {
                view! { <span class="tenue">"—"</span> }.into_any()
            } else {
                otros.iter().enumerate().map(|(i, p)| view! { {(i > 0).then_some(", ")}{link_p(*p)} }).collect_view().into_any()
            };
            let esp = x.especializacion.as_deref().filter(|e| !e.is_empty()).map(|e| format!(" · {}", nombre_especializacion(e))).unwrap_or_default();
            let notas = (!x.notas.is_empty()).then(|| {
                let corto: String = x.notas.chars().take(60).collect();
                view! { <span class="sub" title=x.notas.clone()>{corto}</span> }
            });
            let link = Some(x.link.clone()).filter(|l| util::url_segura(l));
            let boton = {
                let x2 = x.clone();
                let anular = anular.clone();
                let minutos = minutos.clone();
                move || {
                    tick.track();
                    let min = minutos(&x2);
                    (min > 0.0).then(|| {
                        let techo = min.ceil() as i64;
                        let txt = if min < 1.0 { "menos de 1 min".to_string() } else { format!("{techo} min") };
                        let queda = if min < 1.0 || techo == 1 { "queda" } else { "quedan" };
                        let x3 = x2.clone();
                        let anular = anular.clone();
                        view! {
                            " "<button class="btn chico peligro" title=format!("Podés anularla durante {MINUTOS_ANULAR} minutos desde que la cargaste")
                                on:click=move |_| anular(x3.clone())>{format!("Anular ({queda} {txt})")}</button>
                        }
                    })
                }
            };
            view! {
                <tr>
                    <td>{fecha_corta_str(&x.fecha)}{(!x.hora.is_empty()).then(|| view! { <span class="sub">{x.hora.clone()}</span> })}</td>
                    <td><strong>{format!("{}{esp}", tipo_nombre(&x.tipo))}</strong>{notas}</td>
                    <td>{if x.autor_miembro == Some(id) { "Organizó" } else { "Participó" }}</td>
                    <td style="white-space:normal;min-width:140px">{con}</td>
                    <td>{match x.autor_miembro { Some(p) => link_p(p).into_any(), None => "—".into_any() }}</td>
                    <td>{cuando.map(|c| fecha_hora_corta(&c)).filter(|c| !c.is_empty()).unwrap_or_else(|| "—".into())}</td>
                    <td class="acciones">
                        {link.map(|l| view! { <a class="btn chico" href=l target="_blank" rel="noopener noreferrer">"Abrir en Discord ↗"</a> })}
                        {boton}
                    </td>
                </tr>
            }
        }
    };
    let fila2 = fila.clone();
    let vigentes = move || datos.get().map(|d| d.actividades.into_iter().filter(|x| !x.anulada).collect::<Vec<_>>()).unwrap_or_default();
    let anuladas = move || datos.get().map(|d| d.actividades.into_iter().filter(|x| x.anulada).collect::<Vec<_>>()).unwrap_or_default();
    let cuerpo_vigentes = move || {
        let l = vigentes();
        if l.is_empty() {
            let hay_historial = datos.with(|d| d.as_ref().map(|d| !d.hojas.is_empty()).unwrap_or(false));
            let txt = if datos.with(|d| d.is_none()) {
                "Cargando…"
            } else if hay_historial {
                "Este mes no tiene actividades cargadas desde la página. Los números de arriba vienen del historial de los Excel, que no tiene informes."
            } else {
                "Sin actividades registradas en este mes."
            };
            return view! { <tr><td colspan="7" class="vacio">{txt}</td></tr> }.into_any();
        }
        l.into_iter().map(fila.clone()).collect_view().into_any()
    };
    let cabecera = |penultima: &'static str| {
        view! {
            <thead><tr>
                <th>"Fecha"</th><th>"Actividad"</th><th>"Rol"</th><th data-ancho-min="150" data-sin-cortar="">"Con"</th>
                <th data-ancho-min="150" data-sin-cortar="">"Cargada por"</th><th>{penultima}</th><th>"Informe"</th>
            </tr></thead>
        }
    };

    view! {
        {hero}
        <section class="tarjeta perfil-bloque">
            <header class="perfil-bloque-cab">
                <div><h3>"Resumen del mes"</h3><p class="tenue" id="perfil-requisito">{requisito}</p></div>
                <div class="perfil-mes">
                    <div class="selector-anio">
                        <button aria-label="Mes anterior" on:click=move |_| mover(-1)>"‹"</button>
                        <span id="txt-mes-perfil" style="min-width:140px">{nombre_sel}</span>
                        <button aria-label="Mes siguiente" on:click=move |_| mover(1)>"›"</button>
                    </div>
                    <button class="btn chico" id="btn-mes-actual" on:click=move |_| { let h = util::hoy(); sel.set((h.year(), h.month())); }>"Mes actual"</button>
                </div>
            </header>
            <div class="perfil-grupos" id="perfil-totales">{totales}</div>
        </section>

        <section class="tarjeta perfil-bloque">
            <header class="perfil-bloque-cab">
                <h3 id="titulo-actividades">{move || format!("Actividades de {}", nombre_sel())}</h3>
                <span class="perfil-cuenta" id="cuenta-actividades">{move || { let n = vigentes().len() as i64; if n > 0 { plural(n, "actividad", "actividades") } else { String::new() } }}</span>
            </header>
            <div class="envoltorio-tabla"><table class="datos tabla-actividades">
                {cabecera("Registrada el")}
                <tbody id="perfil-actividades">{cuerpo_vigentes}</tbody>
            </table></div>
        </section>

        <section class="tarjeta perfil-bloque" id="bloque-anuladas" hidden=move || anuladas().is_empty()>
            <header class="perfil-bloque-cab"><div>
                <h3 id="titulo-anuladas">{move || format!("Actividades anuladas en {} ({})", nombre_sel(), anuladas().len())}</h3>
                <p class="tenue">"No suman en las tablas. Se muestran solo para control."</p>
            </div></header>
            <div class="envoltorio-tabla"><table class="datos tabla-actividades">
                {cabecera("Anulada el")}
                <tbody id="perfil-anuladas">{move || anuladas().into_iter().map(fila2.clone()).collect_view()}</tbody>
            </table></div>
        </section>
    }
}

// ------------------------------------------------------------------ configuración de la cuenta

fn abrir_config(miembro: RwSignal<Miembro>, ids_bu: Arc<HashSet<i64>>) {
    abrir_modal("Configuración", "modal-config", move || {
        // Viven mientras el modal está abierto (arriba solo se leen datos sin seguimiento: no se redibuja solo).
        let pestana = RwSignal::new("modelo");
        let ocupado = RwSignal::new(false);
        let a = app();
        let p = a.perfil.get_untracked().unwrap_or_default();
        let ids = ids_bu.clone();
        let m = miembro.get_untracked();
        let fila = |t: &'static str, v: AnyView| view! { <div class="config-fila"><span>{t}</span><strong>{v}</strong></div> };
        let tab = move |id: &'static str, t: &'static str| {
            view! { <button type="button" role="tab" class:activa=move || pestana.get() == id on:click=move |_| pestana.set(id)>{t}</button> }
        };
        let opciones = move || {
            let m = miembro.get();
            let lista = modelos_de(&m, &ids);
            let actual = retrato_de(&m, &ids).clave;
            let solo = lista.len() == 1;
            lista
                .into_iter()
                .map(|o| {
                    let activo = o.clave == actual;
                    let clave = o.clave;
                    let elegir = move |_| {
                        if activo || ocupado.get_untracked() {
                            return;
                        }
                        ocupado.set(true);
                        spawn_local(async move {
                            match crate::api::elegir_modelo(Some(clave)).await {
                                Ok(()) => {
                                    aviso("Modelo guardado.");
                                    let id = miembro.try_get_untracked().map(|m| m.id).unwrap_or_default();
                                    if let Ok(Some(nuevo)) = crate::api::obtener_miembro(id).await {
                                        miembro.try_set(nuevo.clone());
                                        if app().mi_miembro_id() == Some(id) {
                                            app().miembro.set(Some(nuevo));
                                        }
                                    }
                                }
                                Err(e) => fallo(&e),
                            }
                            ocupado.try_set(false);
                        });
                    };
                    view! {
                        <button class="modelo-op" class:activo=activo data-modelo=clave disabled=move || solo || ocupado.get() on:click=elegir>
                            <span class=format!("modelo-img {clave}")><img src=o.src alt=""/></span><span>{o.nombre}</span>
                        </button>
                    }
                })
                .collect_view()
        };
        let salir_todos = move |_| {
            spawn_local(async move {
                if !confirmar(
                    "Cerrar sesión en todos lados",
                    "Se va a cerrar tu sesión en todos los dispositivos, incluido este. Después tenés que volver a entrar con Discord.",
                    "Cerrar sesión",
                )
                .await
                {
                    return;
                }
                crate::shell::salir(true).await;
            });
        };
        view! {
            <div class="config-pestanas" role="tablist">
                {tab("modelo", "Modelo")}{tab("cuenta", "Cuenta")}{tab("seguridad", "Seguridad")}
            </div>
            <section class="config-panel" data-panel="modelo" hidden=move || pestana.get() != "modelo">
                <p class="config-ayuda">"Elegí el retrato que se ve en el Escalafón, en tu perfil y en el menú."</p>
                <div class="modelo-opciones" id="modelo-opciones">{opciones}</div>
            </section>
            <section class="config-panel" data-panel="cuenta" hidden=move || pestana.get() != "cuenta">
                {fila("Discord", view! { <ChipDiscord perfil=p.clone()/> }.into_any())}
                {fila("Usuario", p.nombre.clone().into_any())}
                {fila("Rango en la web", nombre_rango(p.rango).into_any())}
                {fila("Miembro vinculado", format!("{} {}", m.grado(), m.nombre).into_any())}
                {(!p.creado_en.is_empty()).then(|| fila("Cuenta creada", fecha_corta_str(&p.creado_en).into_any()))}
                <p class="config-ayuda">"Para cambiar el Discord o el miembro vinculado, pedíselo a un administrador."</p>
            </section>
            <section class="config-panel" data-panel="seguridad" hidden=move || pestana.get() != "seguridad">
                <div class="config-bloque">
                    <h4>"Sesiones abiertas"</h4>
                    <p class="config-ayuda">"Cierra tu sesión en todas las computadoras y celulares donde entraste, incluida esta. Útil si entraste desde una PC que no es tuya."</p>
                    <button type="button" class="btn peligro" id="btn-salir-todos" on:click=salir_todos>"Cerrar sesión en todos lados"</button>
                </div>
            </section>
        }
        .into_any()
    });
}
