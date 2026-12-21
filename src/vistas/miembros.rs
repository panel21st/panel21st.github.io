//! Miembros de la legión: padrón (élites de cualquier rango y de Sargento en adelante) con alta, edición,
//! cambio de rango, baja y reincorporación.
//!
//! Mejoras respecto del original (spec D §10):
//! - Los dados de baja no reaparecen en la tabla después de editar o cambiar un rango (10.1.1).
//! - El CSV protege SteamID64 y Discord ID (no el SteamID) para que Excel no los pase a notación científica (10.1.2).
//! - Cancelar "SteamID repetido" o un error al guardar NO pierden lo tipeado: el formulario queda abierto (10.1.3).
//! - La columna del botón de rango se llama "Cambio de rango" (no dos "Rango") (10.1.12).
//! - El formulario solo ofrece lo que el servidor acepta: sin rangos de Comandante para quien no es Mariscal, sin cambiar el
//!   propio rango, y la categoría sale sola del rango (10.1.13). Se validan formato de SteamID/SteamID64 y Discord repetido,
//!   y los errores se ven dentro del formulario (10.2.8).
//! - "Dados de baja" lo ve quien puede reincorporar (el servidor se lo permite a todo Comandante); borrar del todo sigue
//!   siendo solo del Administrador Web (10.1.14).
//! - La BU se vuelve a consultar al entrar (10.1.10).

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use crate::config::{nombre_elite, CATEGORIAS_MIEMBRO, ELITES, ICONICOS};
use crate::estado::app;
#[allow(unused_imports)]
use crate::estado::Ruta;
use crate::modelos::{ordenar_miembros, Miembro};
use crate::sb::realtime::suscribir_vista;
use crate::sb::rest::{de, rpc, rpc_sin};
use crate::sb::Error;
use crate::ui::fecha::SelectorFecha;
use crate::ui::{abrir_modal, aviso, aviso_error, cerrar_modal_id, confirmar, fallo, hay_modal, valor, Vacio};
use crate::util::{
    categoria_de_rango, celda_csv, descargar, es_de_legion, es_elite_sin_sgt, indice_rango, mover_mes, nombre_mes,
    norm_rango, rangos_desc, steam_a64, steam_desde64,
};
use crate::vistas::escalafon::{ids_bu_fresco, RANGOS_STAFF};
use crate::vistas::orden;

// ------------------------------------------------------------------ piezas que usan otras vistas de este grupo

/// Id de un modal abierto con `abrir`, para cerrarlo desde adentro.
#[derive(Clone)]
pub struct ModalId(Arc<AtomicU64>);
impl ModalId {
    pub fn cerrar(&self) {
        cerrar_modal_id(self.0.load(Ordering::Relaxed));
    }
}

/// `abrir_modal` que le pasa a la vista su propio id (para cerrarlo aunque haya otro modal encima).
pub fn abrir(titulo: impl Into<String>, clase: &'static str, vista: impl Fn(ModalId) -> AnyView + Send + Sync + 'static) -> u64 {
    let cel = Arc::new(AtomicU64::new(0));
    let c2 = cel.clone();
    let id = abrir_modal(titulo, clase, move || vista(ModalId(c2.clone())));
    cel.store(id, Ordering::Relaxed);
    id
}

/// Copia al portapapeles y dice si se pudo.
pub async fn copiar_texto(t: &str) -> bool {
    let p = crate::util::window().navigator().clipboard().write_text(t);
    wasm_bindgen_futures::JsFuture::from(p).await.is_ok()
}

/// Categorías como se ven en Miembros (los élites que no llegan a Sargento van aparte).
pub const CATS_VISTA: [(&str, &str); 4] =
    [("comandantes", "Comandantes"), ("oficiales", "Oficiales"), ("suboficiales", "Suboficiales"), ("elites", "Élites")];

pub fn cat_vista(m: &Miembro) -> String {
    if es_elite_sin_sgt(m.grado(), m.elite()) {
        "elites".into()
    } else {
        m.categoria.clone()
    }
}

fn titulo_cat_vista(m: &Miembro) -> String {
    let c = cat_vista(m);
    CATS_VISTA
        .iter()
        .find(|x| x.0 == c)
        .map(|x| x.1.to_string())
        .unwrap_or_else(|| {
            let t = crate::config::titulo_categoria(&m.categoria);
            if t.is_empty() { m.categoria.clone() } else { t.to_string() }
        })
}

fn es_cmd(g: &str) -> bool {
    categoria_de_rango(g) == Some("comandantes")
}

fn idx(g: &str) -> i32 {
    indice_rango(g).map(|i| i as i32).unwrap_or(-1)
}

fn opt(s: &Option<String>) -> String {
    s.clone().unwrap_or_default()
}

// ------------------------------------------------------------------ vista

#[derive(Clone, Copy)]
struct Ctx {
    todos: RwSignal<Vec<Miembro>>,
    cat: RwSignal<String>,
    editable: bool,
    ve_rango: bool,
    admin: bool,
    mi_rango: i32,
    mi_miembro: Option<i64>,
}

impl Ctx {
    fn puedo_cambiar_rango(&self, m: &Miembro) -> bool {
        self.ve_rango && (Some(m.id) != self.mi_miembro || self.mi_rango >= 8) && (self.mi_rango >= 7 || !es_cmd(m.grado()))
    }
}

/// Activos y de la legión, en el orden de siempre (categoría, rango, orden manual, nombre).
fn de_la_lista(todos: &[Miembro]) -> Vec<Miembro> {
    let mut l: Vec<Miembro> = todos.iter().filter(|m| m.activo && es_de_legion(m.grado(), m.elite())).cloned().collect();
    ordenar_miembros(&mut l);
    l
}

async fn recargar_todos(todos: RwSignal<Vec<Miembro>>) -> Result<(), Error> {
    let v = crate::api::listar_miembros().await?;
    todos.try_set(v);
    Ok(())
}

#[component]
pub fn Miembros(ruta: Ruta) -> impl IntoView {
    let _ = ruta;
    orden::usar_orden();
    let a = app();
    let ctx = Ctx {
        todos: RwSignal::new(vec![]),
        cat: RwSignal::new(String::new()),
        editable: a.puede_editar_seccion("miembros"),
        ve_rango: a.mi_rango() >= 6,
        admin: a.es_admin(),
        mi_rango: a.mi_rango(),
        mi_miembro: a.mi_miembro_id(),
    };
    let ids_bu = RwSignal::new(Arc::new(HashSet::<i64>::new()));
    let con_cuenta: RwSignal<Option<Arc<HashSet<i64>>>> = RwSignal::new(None);
    let estado: RwSignal<Option<Result<(), String>>> = RwSignal::new(None);
    let texto = RwSignal::new(String::new());

    spawn_local(async move {
        let (m, ids, cc) = futures::join!(
            crate::api::listar_miembros(),
            ids_bu_fresco(),
            rpc::<Vec<i64>>("miembros_con_cuenta", json!({}))
        );
        ids_bu.try_set(ids);
        con_cuenta.try_set(cc.ok().map(|l| Arc::new(l.into_iter().collect())));
        match m {
            Ok(v) => {
                ctx.todos.try_set(v);
                estado.try_set(Some(Ok(())));
            }
            Err(e) => {
                estado.try_set(Some(Err(e.mensaje)));
            }
        }
    });
    suscribir_vista(&["miembros"], move || {
        if !hay_modal() && !orden::guardando() {
            spawn_local(async move {
                let _ = recargar_todos(ctx.todos).await;
            });
        }
    });

    let miembros = Memo::new(move |_| ctx.todos.with(|t| de_la_lista(t)));
    let filtrados = Memo::new(move |_| {
        let t = texto.get().trim().to_lowercase();
        let c = ctx.cat.get();
        let ids = ids_bu.get();
        miembros.with(|l| {
            l.iter()
                .filter(|m| c.is_empty() || cat_vista(m) == c)
                .filter(|m| {
                    t.is_empty()
                        || [
                            m.nombre.clone(),
                            m.grado().to_string(),
                            opt(&m.nombre_jedi),
                            opt(&m.nombre_iconico),
                            m.elite().to_string(),
                            nombre_elite(m.elite()).unwrap_or("").to_string(),
                            opt(&m.discord_id),
                            opt(&m.steam_id),
                            opt(&m.steam_id64),
                            if ids.contains(&m.id) { "BU".into() } else { String::new() },
                        ]
                        .iter()
                        .any(|v| v.to_lowercase().contains(&t))
                })
                .cloned()
                .collect::<Vec<_>>()
        })
    });
    let n_bajas = Memo::new(move |_| ctx.todos.with(|t| t.iter().filter(|m| !m.activo).count()));
    let n_cols = 9 + ctx.editable as usize + ctx.ve_rango as usize;

    let resumen = move || {
        CATS_VISTA
            .iter()
            .map(|(k, t)| {
                let k = *k;
                let n = miembros.with(|l| l.iter().filter(|m| cat_vista(m) == k).count());
                view! {
                    <div class="tarjeta tarjeta-link" data-cat=k on:click=move |_| {
                        ctx.cat.update(|c| if c == k { c.clear() } else { *c = k.to_string() });
                    }>
                        <div class="dato-grande">{n}</div>
                        <div class="dato-etiqueta">{*t}</div>
                    </div>
                }
            })
            .collect_view()
    };

    let filas = move || {
        let lista = filtrados.get();
        if lista.is_empty() {
            let msg = if miembros.with(|l| l.is_empty()) { "Todavía no hay miembros cargados." } else { "Ningún miembro coincide con el filtro." };
            return vec![view! { <tr><td colspan=n_cols class="vacio">{msg}</td></tr> }.into_any()];
        }
        let ids = ids_bu.get();
        let cc = con_cuenta.get();
        let mut out: Vec<AnyView> = vec![];
        for (cat, titulo) in CATS_VISTA {
            let grupo: Vec<&Miembro> = lista.iter().filter(|m| cat_vista(m) == cat).collect();
            if grupo.is_empty() {
                continue;
            }
            out.push(view! { <tr class="fila-grupo"><td colspan=n_cols>{titulo}" "<span>{grupo.len()}</span></td></tr> }.into_any());
            out.extend(grupo.into_iter().map(|m| fila(ctx, m.clone(), &ids, &cc).into_any()));
        }
        let otros: Vec<&Miembro> = lista.iter().filter(|m| !CATS_VISTA.iter().any(|c| c.0 == cat_vista(m))).collect();
        if !otros.is_empty() {
            out.push(view! { <tr class="fila-grupo"><td colspan=n_cols>"Sin categoría "<span>{otros.len()}</span></td></tr> }.into_any());
            out.extend(otros.into_iter().map(|m| fila(ctx, m.clone(), &ids, &cc).into_any()));
        }
        out
    };

    let exportar = move |_| {
        let ids = ids_bu.get_untracked();
        let enc = ["Rango", "Nombre clon", "Nombre Jedi", "Icónico", "Categoría", "Élite", "BU", "SteamID", "SteamID64", "Discord", "Notas"];
        let mut lineas = vec![enc.iter().map(|v| celda_csv(v, false)).collect::<Vec<_>>().join(";")];
        for m in filtrados.get_untracked() {
            let fila = [
                if es_elite_sin_sgt(m.grado(), m.elite()) { String::new() } else { m.grado().to_string() },
                m.nombre.clone(),
                opt(&m.nombre_jedi),
                if m.tiene_iconico() { opt(&m.nombre_iconico) } else { "No".into() },
                titulo_cat_vista(&m),
                if crate::config::es_elite(m.elite()) { m.elite().to_string() } else { "No".into() },
                if ids.contains(&m.id) { "BU".into() } else { "No".into() },
                opt(&m.steam_id),
                opt(&m.steam_id64),
                opt(&m.discord_id),
                opt(&m.notas),
            ];
            // El ="..." evita que Excel convierta SteamID64 y Discord ID en notación científica.
            lineas.push(fila.iter().enumerate().map(|(i, v)| celda_csv(v, i == 8 || i == 9)).collect::<Vec<_>>().join(";"));
        }
        descargar("miembros_legion.csv", &lineas.join("\r\n"), "text/csv;charset=utf-8");
    };

    let cuerpo = move || match estado.get() {
        None => view! { <Vacio texto="Cargando…"/> }.into_any(),
        Some(Err(e)) => view! { <Vacio texto=e/> }.into_any(),
        Some(Ok(())) => view! {
            <div class="rejilla" id="resumen-miembros" style="margin-bottom:18px;grid-template-columns:repeat(auto-fill,minmax(150px,1fr))">
                {resumen}
            </div>
            <div class="herramientas">
                <input class="entrada" id="buscar" placeholder="Buscar nombre, rango, SteamID, Discord, élite…" style="max-width:320px"
                    prop:value=move || texto.get() on:input=move |e| texto.set(valor(&e))/>
                <select class="entrada" id="filtro-cat" style="max-width:220px" prop:value=move || ctx.cat.get()
                    on:change=move |e| ctx.cat.set(valor(&e))>
                    <option value="" prop:selected=move || ctx.cat.get().is_empty()>"Todas las categorías"</option>
                    {CATS_VISTA.iter().map(|(k, t)| {
                        let k = *k;
                        view! { <option value=k prop:selected=move || ctx.cat.get() == k>{*t}</option> }
                    }).collect_view()}
                </select>
                <span class="espacio"></span>
                <button class="btn chico" id="btn-csv-miembros" on:click=exportar>"Exportar CSV"</button>
                {ctx.editable.then(|| view! {
                    <button class="btn chico" id="btn-bajas" hidden=move || n_bajas.get() == 0 on:click=move |_| ver_bajas(ctx)>
                        {move || format!("Dados de baja ({})", n_bajas.get())}
                    </button>
                })}
                {ctx.editable.then(|| view! {
                    <button class="btn primario" id="btn-nuevo" on:click=move |_| formulario(ctx, None)>"+ Agregar miembro"</button>
                })}
            </div>
            <div class="envoltorio-tabla"><table class="datos tabla-miembros"><thead><tr>
                <th>"Rango"</th><th data-ancho-min="150" data-sin-cortar="">"Nombre clon"</th><th data-ancho-min="170" data-sin-cortar="">"Nombre Jedi"</th>
                <th>"Icónico"</th><th>"Categoría"</th><th>"Élite"</th><th>"BU"</th><th>"SteamID"</th><th>"Discord"</th>
                {ctx.ve_rango.then(|| view! { <th>"Cambio de rango"</th> })}
                {ctx.editable.then(|| view! { <th></th> })}
            </tr></thead><tbody id="cuerpo-miembros">{filas}</tbody></table></div>
            <p class="ayuda">"Clic en un SteamID o Discord para copiarlo · el SteamID64 abre el perfil de Steam · dentro de cada categoría se ordena por rango."</p>
        }
        .into_any(),
    };
    view! { <div>{cuerpo}</div> }
}

fn boton_copiar(valor: String, tipo: &'static str) -> impl IntoView {
    let v = valor.clone();
    view! {
        <button class="copiar mono" title=format!("Copiar {tipo}") on:click=move |_| {
            let v = v.clone();
            spawn_local(async move {
                if copiar_texto(&v).await { aviso(format!("{tipo} copiado.")); } else { aviso_error("No se pudo copiar."); }
            });
        }>{valor}</button>
    }
}

fn insignia_cuenta(m: &Miembro, cc: &Option<Arc<HashSet<i64>>>) -> Option<AnyView> {
    let cc = cc.as_ref()?;
    Some(if cc.contains(&m.id) {
        view! {
            <span class="verificado" title="Verificado: ya tiene cuenta en el panel" aria-label="Verificado">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5l4.5 4.5L19 7.5"/></svg>
            </span>
        }
        .into_any()
    } else {
        view! { <span class="sin-cuenta" title="Todavía no se registró en el panel">"sin cuenta"</span> }.into_any()
    })
}

fn tenue(t: &'static str) -> AnyView {
    view! { <span class="tenue">{t}</span> }.into_any()
}

fn fila(ctx: Ctx, m: Miembro, ids: &Arc<HashSet<i64>>, cc: &Option<Arc<HashSet<i64>>>) -> impl IntoView {
    let rango = if es_elite_sin_sgt(m.grado(), m.elite()) {
        tenue("—")
    } else {
        let g = if m.grado().is_empty() { "—".to_string() } else { m.grado().to_string() };
        view! { <strong>{g}</strong> }.into_any()
    };
    let notas = opt(&m.notas);
    let jedi = opt(&m.nombre_jedi);
    let iconico = m.tiene_iconico().then(|| opt(&m.nombre_iconico));
    let elite = nombre_elite(m.elite()).map(|n| (m.elite().to_string(), n));
    let en_bu = ids.contains(&m.id);
    let steam = opt(&m.steam_id);
    let s64 = opt(&m.steam_id64);
    let discord = opt(&m.discord_id);
    let puede_rango = ctx.puedo_cambiar_rango(&m);
    let (m1, m2, m3) = (m.clone(), m.clone(), m.clone());
    view! {
        <tr data-mid=m.id data-rango=orden::rango_attr(m.grado()) draggable=orden::draggable()>
            <td>{rango}</td>
            <td>
                <a class="link-perfil" href=format!("#/perfil?id={}", m.id)><strong>{m.nombre.clone()}</strong></a>
                {insignia_cuenta(&m, cc)}
                {(!notas.is_empty()).then(|| view! { " "<span class="nota" title=notas.clone()>"ⓘ"</span> })}
            </td>
            <td>{if jedi.is_empty() { tenue("—") } else { view! { {jedi} }.into_any() }}</td>
            <td>{match iconico { Some(i) => view! { <span class="etiqueta admin">{i}</span> }.into_any(), None => tenue("No") }}</td>
            <td>{titulo_cat_vista(&m)}</td>
            <td>{match elite { Some((k, n)) => view! { <span class="etiqueta admin" title=n>{k}</span> }.into_any(), None => tenue("No") }}</td>
            <td>{if en_bu { view! { <span class="etiqueta bu" title="Miembro de la Blackout Unit">"BU"</span> }.into_any() } else { tenue("No") }}</td>
            <td class="steam">
                {if steam.is_empty() { tenue("—") } else { boton_copiar(steam, "SteamID").into_any() }}
                {(!s64.is_empty() && s64.chars().all(|c| c.is_ascii_digit())).then(|| view! {
                    " "<a class="sub mono" href=format!("https://steamcommunity.com/profiles/{s64}") target="_blank" rel="noopener noreferrer">{s64.clone()}</a>
                })}
            </td>
            <td>{if discord.is_empty() { tenue("—") } else { boton_copiar(discord, "Discord ID").into_any() }}</td>
            {ctx.ve_rango.then(|| view! {
                <td>{puede_rango.then(|| view! {
                    <button class="btn chico" title="Ascender o cambiar el rango" on:click=move |_| cambiar_rango(ctx, m1.clone())>"⇅ Cambiar rango"</button>
                })}</td>
            })}
            {ctx.editable.then(|| view! {
                <td class="acciones">
                    <button class="btn chico" on:click=move |_| formulario(ctx, Some(m2.clone()))>"Editar"</button>
                    " "
                    <button class="btn chico peligro" on:click=move |_| dar_baja(ctx, m3.clone())>"Dar de baja"</button>
                </td>
            })}
        </tr>
    }
}

// ------------------------------------------------------------------ alta / edición

/// Opciones de un select con la elegida según la señal.
fn opciones(lista: Vec<(String, String, bool)>, sel: RwSignal<String>) -> impl IntoView {
    lista
        .into_iter()
        .map(|(v, t, deshab)| {
            let v2 = v.clone();
            view! { <option value=v disabled=deshab prop:selected=move || sel.get() == v2>{t}</option> }
        })
        .collect_view()
}

fn formulario(ctx: Ctx, m: Option<Miembro>) {
    let titulo = match &m {
        Some(m) => format!("Editar · {} {}", m.grado(), m.nombre).replace("  ", " "),
        None => "Agregar miembro".into(),
    };
    abrir(titulo, "", move |modal| form_miembro(ctx, m.clone(), modal).into_any());
}

fn form_miembro(ctx: Ctx, m: Option<Miembro>, modal: ModalId) -> impl IntoView {
    let nuevo = m.is_none();
    let base = m.clone().unwrap_or_else(|| {
        let c = ctx.cat.get_untracked();
        Miembro {
            categoria: if CATEGORIAS_MIEMBRO.iter().any(|x| x.0 == c) { c } else { "suboficiales".into() },
            nombre_iconico: Some("No".into()),
            activo: true,
            ..Default::default()
        }
    });
    let id = m.as_ref().map(|x| x.id);
    let grado_orig = base.grado().to_string();
    let grado = RwSignal::new(grado_orig.clone());
    let nombre = RwSignal::new(base.nombre.clone());
    let categoria = RwSignal::new(base.categoria.clone());
    let jedi = RwSignal::new(opt(&base.nombre_jedi));
    let iconico_actual = if base.tiene_iconico() { opt(&base.nombre_iconico) } else { String::new() };
    let iconico = RwSignal::new(if iconico_actual.is_empty() {
        "No".to_string()
    } else {
        ICONICOS.iter().find(|ic| ic.to_lowercase() == iconico_actual.to_lowercase()).map(|s| s.to_string()).unwrap_or(iconico_actual.clone())
    });
    let fecha = RwSignal::new(opt(&base.fecha_ingreso).get(..10).unwrap_or("").to_string());
    let elite = RwSignal::new(if crate::config::es_elite(base.elite()) { base.elite().to_string() } else { String::new() });
    let discord = RwSignal::new(opt(&base.discord_id));
    let steam = RwSignal::new(opt(&base.steam_id));
    let steam64 = RwSignal::new(opt(&base.steam_id64));
    let staff = RwSignal::new(opt(&base.rango_staff));
    let notas = RwSignal::new(opt(&base.notas));
    let error_steam = RwSignal::new(String::new());
    let error = RwSignal::new(String::new());
    let ocupado = RwSignal::new(false);

    // Qué rangos se pueden elegir (el servidor rechaza lo demás).
    let propio = id.is_some() && id == ctx.mi_miembro;
    let grado_fijo = !nuevo && ((propio && !ctx.admin) || (ctx.mi_rango < 7 && es_cmd(&grado_orig)));
    let mut ops_rango = vec![(String::new(), "— Elegir —".to_string(), false)];
    if !grado_orig.is_empty() && indice_rango(&grado_orig).is_none() {
        ops_rango.push((grado_orig.clone(), format!("{grado_orig} (fuera de la lista)"), false));
    }
    let actual_lista = indice_rango(&grado_orig).map(|i| crate::config::RANGOS_LEGION[i]);
    if actual_lista.is_some() {
        grado.set(actual_lista.unwrap().to_string());
    }
    for r in rangos_desc() {
        if ctx.mi_rango < 7 && es_cmd(r) && Some(r) != actual_lista {
            continue;
        }
        ops_rango.push((r.to_string(), r.to_string(), false));
    }
    // Icónicos: los que ya tiene otro miembro, deshabilitados y con el nombre del portador.
    let portadores: Vec<Miembro> = ctx.todos.with_untracked(|t| de_la_lista(t)).into_iter().filter(|x| Some(x.id) != id && x.tiene_iconico()).collect();
    let mut ops_iconico = vec![("No".to_string(), "No".to_string(), false)];
    if !iconico_actual.is_empty() && !ICONICOS.iter().any(|ic| ic.to_lowercase() == iconico_actual.to_lowercase()) {
        ops_iconico.push((iconico_actual.clone(), format!("{iconico_actual} (fuera de la lista)"), false));
    }
    for ic in ICONICOS {
        let p = portadores.iter().find(|x| opt(&x.nombre_iconico).to_lowercase() == ic.to_lowercase());
        let t = match p {
            Some(p) => format!("{ic} — {} {}", p.grado(), p.nombre),
            None => ic.to_string(),
        };
        ops_iconico.push((ic.to_string(), t, p.is_some()));
    }
    let ops_cat: Vec<_> = CATEGORIAS_MIEMBRO.iter().map(|c| (c.0.to_string(), c.1.to_string(), false)).collect();
    let mut ops_elite = vec![(String::new(), "No".to_string(), false)];
    ops_elite.extend(ELITES.iter().map(|(k, t)| (k.to_string(), format!("{k} · {t}"), false)));
    let mut ops_staff = vec![(String::new(), "No está en el staff".to_string(), false)];
    ops_staff.extend(RANGOS_STAFF.iter().map(|r| (r.0.to_string(), r.0.to_string(), false)));
    // La categoría sale sola del rango (el servidor la recalcula igual); a mano solo sin rango conocido o siendo admin.
    let cat_auto = move || !ctx.admin && categoria_de_rango(&grado.get()).is_some();

    let modal2 = modal.clone();
    let enviar = move |e: leptos::ev::SubmitEvent| {
        e.prevent_default();
        if ocupado.get_untracked() {
            return;
        }
        let modal = modal2.clone();
        let base = base.clone();
        let grado_orig = grado_orig.clone();
        spawn_local(async move {
            error.set(String::new());
            let sid = steam.get_untracked().trim().to_string();
            let s64 = steam64.get_untracked().trim().to_string();
            let err = |t: String| {
                error.try_set(t.clone());
                aviso_error(t);
            };
            if !sid.is_empty() && !s64.is_empty() && sid.to_uppercase().starts_with("STEAM_") {
                if let Some(calc) = steam_a64(&sid) {
                    if calc != s64 {
                        error_steam.set(format!("El SteamID y el SteamID64 no coinciden. Para {sid} el correcto es {calc}."));
                        return;
                    }
                }
            }
            if sid != opt(&base.steam_id) && !sid.is_empty() && !(sid.to_uppercase().starts_with("STEAM_") && steam_a64(&sid).is_some()) {
                return err("El SteamID no es válido: tiene que ser como STEAM_0:0:123456.".into());
            }
            if s64 != opt(&base.steam_id64) && !s64.is_empty() && steam_desde64(&s64).is_none() {
                return err("El SteamID64 no es válido: son 17 números que empiezan con 7656119.".into());
            }
            let g = grado.get_untracked().trim().to_string();
            let el = elite.get_untracked();
            if !es_de_legion(&g, &el) {
                return err("Solo se cargan miembros de Sargento (SGT) en adelante, o élites.".into());
            }
            let did = discord.get_untracked().trim().to_string();
            if did.chars().any(char::is_whitespace) {
                return err("El Discord no puede tener espacios.".into());
            }
            let n = nombre.get_untracked().trim().to_string();
            if n.is_empty() {
                return err("Poné el nombre clon.".into());
            }
            let cambia_grado = norm_rango(&g) != norm_rango(&grado_orig);
            if cambia_grado && !nuevo && propio && !ctx.admin {
                return err("No podés cambiarte el rango a vos mismo.".into());
            }
            if cambia_grado && ctx.mi_rango < 7 && (es_cmd(&g) || es_cmd(&grado_orig)) {
                return err("El rango de Comandante en adelante solo lo puede cambiar un Mariscal.".into());
            }
            let todos = ctx.todos.try_get_untracked().unwrap_or_default();
            if !sid.is_empty() {
                if let Some(r) = todos.iter().find(|x| Some(x.id) != id && x.steam_id.as_deref() == Some(sid.as_str())) {
                    if !confirmar("SteamID repetido", &format!("{} {} ya tiene ese SteamID. ¿Guardar igual?", r.grado(), r.nombre), "Guardar igual").await {
                        return;
                    }
                }
            }
            if !did.is_empty() {
                if let Some(r) = todos.iter().find(|x| Some(x.id) != id && x.discord_id.as_deref().map(|d| d.eq_ignore_ascii_case(&did)).unwrap_or(false)) {
                    if !confirmar("Discord repetido", &format!("{} {} ya tiene ese Discord. ¿Guardar igual?", r.grado(), r.nombre), "Guardar igual").await {
                        return;
                    }
                }
            }
            let cat = match categoria_de_rango(&g) {
                Some(c) if !ctx.admin => c.to_string(),
                _ => categoria.get_untracked(),
            };
            let fi = fecha.get_untracked();
            let ic = iconico.get_untracked();
            let mut cuerpo = json!({
                "nombre": n, "grado": g, "categoria": cat, "nombre_jedi": jedi.get_untracked().trim(),
                "nombre_iconico": if ic.is_empty() { "No".to_string() } else { ic },
                "elite": el, "discord_id": did, "steam_id": sid, "steam_id64": s64,
                "fecha_ingreso": if fi.is_empty() { serde_json::Value::Null } else { json!(fi) },
                "notas": notas.get_untracked().trim(), "activo": true,
            });
            if ctx.admin {
                let s = staff.get_untracked();
                cuerpo["rango_staff"] = if s.is_empty() { serde_json::Value::Null } else { json!(s) };
            }
            ocupado.set(true);
            let r: Result<Vec<Miembro>, Error> = match id {
                Some(id) => de("miembros").eq("id", id).update(&cuerpo).await,
                None => de("miembros").insert(&cuerpo).await,
            };
            ocupado.try_set(false);
            match r.and_then(|mut v| v.pop().ok_or_else(|| Error::nuevo("No tenés permiso para hacer esto."))) {
                Ok(g) => {
                    ctx.todos.try_update(|t| match t.iter_mut().find(|x| x.id == g.id) {
                        Some(x) => *x = g.clone(),
                        None => t.push(g.clone()),
                    });
                    modal.cerrar();
                    aviso("Miembro guardado.");
                }
                Err(e) => {
                    error.try_set(e.mensaje.clone());
                    fallo(&e);
                }
            }
        });
    };

    view! {
        <form id="form-miembro" on:submit=enviar>
            <div class="fila-campos">
                <label class="campo"><span>"Rango"</span>
                    <select name="grado" disabled=grado_fijo
                        title=if grado_fijo { "No podés cambiar este rango" } else { "" }
                        on:change=move |e| {
                            let v = valor(&e);
                            if let Some(c) = categoria_de_rango(&v) { categoria.set(c.to_string()); }
                            grado.set(v);
                        }>
                        {opciones(ops_rango, grado)}
                    </select></label>
                <label class="campo"><span>"Nombre clon *"</span>
                    <input name="nombre" required maxlength="60" prop:value=move || nombre.get() on:input=move |e| nombre.set(valor(&e))/></label>
            </div>
            <div class="fila-campos">
                <label class="campo"><span>"Categoría"</span>
                    <select name="categoria" disabled=cat_auto on:change=move |e| categoria.set(valor(&e))>{opciones(ops_cat, categoria)}</select></label>
                <label class="campo"><span>"Nombre Jedi"</span>
                    <input name="nombre_jedi" maxlength="60" placeholder="Vacío si no tiene" prop:value=move || jedi.get() on:input=move |e| jedi.set(valor(&e))/></label>
            </div>
            <div class="fila-campos">
                <label class="campo"><span>"Icónico"</span>
                    <select name="nombre_iconico" on:change=move |e| iconico.set(valor(&e))>{opciones(ops_iconico, iconico)}</select></label>
                <div class="campo"><span>"Fecha de ingreso"</span><SelectorFecha valor=fecha/></div>
            </div>
            <div class="fila-campos">
                <label class="campo"><span>"Élite"</span>
                    <select name="elite" on:change=move |e| elite.set(valor(&e))>{opciones(ops_elite, elite)}</select></label>
                <label class="campo"><span>"Discord"</span>
                    <input name="discord_id" maxlength="40" class="mono" placeholder="Usuario o ID" prop:value=move || discord.get() on:input=move |e| discord.set(valor(&e))/></label>
            </div>
            <div class="fila-campos">
                <label class="campo"><span>"SteamID"</span>
                    <input name="steam_id" maxlength="40" class="mono" placeholder="STEAM_0:0:123456" prop:value=move || steam.get()
                        on:input=move |e| {
                            let v = valor(&e);
                            if v.trim().to_uppercase().starts_with("STEAM_") { if let Some(x) = steam_a64(&v) { steam64.set(x); } }
                            error_steam.set(String::new());
                            steam.set(v);
                        }/></label>
                <label class="campo"><span>"SteamID64"</span>
                    <input name="steam_id64" maxlength="20" class="mono" placeholder="7656119…" prop:value=move || steam64.get()
                        on:input=move |e| {
                            let v = valor(&e);
                            if let Some(x) = steam_desde64(&v) { steam.set(x); }
                            error_steam.set(String::new());
                            steam64.set(v);
                        }/></label>
            </div>
            <p class="ayuda" id="aviso-steam" style="margin:-6px 0 12px">
                {move || {
                    let e = error_steam.get();
                    if e.is_empty() { view! { "Completá uno de los dos y el otro se calcula solo." }.into_any() }
                    else { view! { <span style="color:var(--peligro)">{e}</span> }.into_any() }
                }}
            </p>
            {ctx.admin.then(|| view! {
                <label class="campo"><span>"Rango Staff "<small class="tenue">"(solo Administrador Web)"</small></span>
                    <select name="rango_staff" on:change=move |e| staff.set(valor(&e))>{opciones(ops_staff, staff)}</select></label>
            })}
            <label class="campo"><span>"Notas"</span>
                <textarea name="notas" maxlength="500" prop:value=move || notas.get() on:input=move |e| notas.set(valor(&e))></textarea></label>
            <Show when=move || !error.get().is_empty()>
                <p class="ayuda" style="color:var(--peligro);margin:0 0 10px">{move || error.get()}</p>
            </Show>
            <div class="modal-pie">
                <button type="button" class="btn" on:click=move |_| modal.cerrar()>"Cancelar"</button>
                <button class="btn primario" disabled=move || ocupado.get()>"Guardar"</button>
            </div>
        </form>
    }
}

// ------------------------------------------------------------------ cambiar rango

fn cambiar_rango(ctx: Ctx, m: Miembro) {
    abrir(format!("Cambiar rango · {} {}", m.grado(), m.nombre), "", move |modal| form_rango(ctx, m.clone(), modal).into_any());
}

fn form_rango(ctx: Ctx, m: Miembro, modal: ModalId) -> impl IntoView {
    let actual = norm_rango(m.grado());
    let lista: Vec<&'static str> =
        rangos_desc().filter(|r| es_de_legion(r, m.elite()) && (ctx.mi_rango >= 7 || !es_cmd(r))).collect();
    let inicial = lista.iter().find(|r| norm_rango(r) == actual).map(|r| r.to_string()).unwrap_or_else(|| lista.first().map(|r| r.to_string()).unwrap_or_default());
    let grado = RwSignal::new(inicial);
    let ocupado = RwSignal::new(false);
    let (g0, cat0) = (m.grado().to_string(), m.categoria.clone());
    let explicacion = move || {
        let nuevo = grado.get();
        let d = idx(&nuevo) - idx(&g0);
        if d == 0 {
            return "Es el rango que ya tiene.".to_string();
        }
        let sig = nombre_mes(mes_siguiente());
        let cat = categoria_de_rango(&nuevo);
        let resto = match cat {
            Some(c) if c != cat0 => format!(
                " En las planillas sigue como {g0} ({}) hasta fin de mes; desde {sig} figura en {}.",
                crate::config::titulo_categoria(&cat0),
                crate::config::titulo_categoria(c)
            ),
            _ => format!(" En las planillas el nuevo rango rige desde {sig}."),
        };
        format!("{}: {g0} → {nuevo}.{resto}", if d > 0 { "Ascenso" } else { "Descenso" })
    };
    let m2 = m.clone();
    let modal2 = modal.clone();
    let actual2 = actual.clone();
    let enviar = move |e: leptos::ev::SubmitEvent| {
        e.prevent_default();
        let g = grado.get_untracked();
        if norm_rango(&g) == actual2 {
            modal2.cerrar();
            return;
        }
        let (m, modal) = (m2.clone(), modal2.clone());
        ocupado.set(true);
        spawn_local(async move {
            let r: Result<Miembro, Error> = rpc("cambiar_grado_miembro", json!({ "p_miembro": m.id, "p_grado": g })).await;
            ocupado.try_set(false);
            match r {
                Ok(n) => {
                    ctx.todos.try_update(|t| {
                        if let Some(x) = t.iter_mut().find(|x| x.id == n.id) {
                            *x = n.clone();
                        }
                    });
                    modal.cerrar();
                    aviso(format!("{}: {} → {}", m.nombre, m.grado(), n.grado()));
                }
                Err(e) => fallo(&e),
            }
        });
    };
    let ops = lista
        .into_iter()
        .map(|r| {
            let es = norm_rango(r) == actual;
            (r.to_string(), format!("{r}{}", if es { " (actual)" } else { "" }), false)
        })
        .collect();
    view! {
        <form id="form-rango" on:submit=enviar>
            <label class="campo"><span>"Nuevo rango"</span>
                <select name="grado" on:change=move |e| grado.set(valor(&e))>{opciones(ops, grado)}</select></label>
            <p class="ayuda" id="rango-cambio" style="margin:-4px 0 14px">{explicacion}</p>
            {(ctx.mi_rango < 7).then(|| view! {
                <p class="ayuda" style="margin:0 0 14px">"El rango de Comandante en adelante solo lo puede cambiar un Mariscal."</p>
            })}
            <div class="modal-pie">
                <button type="button" class="btn" on:click=move |_| modal.cerrar()>"Cancelar"</button>
                <button class="btn primario" disabled=move || ocupado.get()>"Guardar"</button>
            </div>
        </form>
    }
}

/// Número (1–12) del mes que viene (hora de España).
fn mes_siguiente() -> u32 {
    use chrono::Datelike;
    crate::util::hoy().month() % 12 + 1
}

// ------------------------------------------------------------------ baja, reincorporación y borrado

fn dar_baja(ctx: Ctx, m: Miembro) {
    spawn_local(async move {
        let msg = format!(
            "¿Dar de baja a {} {}? Sale de la lista de miembros y de las planillas desde el mes que viene. En las planillas de este mes y de los anteriores sigue figurando con todos sus registros. Se puede reincorporar desde \"Dados de baja\".",
            m.grado(),
            m.nombre
        );
        if !confirmar("Dar de baja", &msg, "Dar de baja").await {
            return;
        }
        let r = rpc_sin("dar_baja_miembro", json!({ "p_miembro": m.id, "p_baja": true })).await;
        match r {
            Ok(()) => {
                let _ = recargar_todos(ctx.todos).await;
                aviso(format!("{} quedó dado de baja.", m.nombre));
            }
            Err(e) => fallo(&e),
        }
    });
}

/// "Diciembre 2026" = el mes anterior a `baja_desde` (la última planilla donde figura).
fn mes_baja(f: &Option<String>) -> String {
    let Some(d) = f.as_deref().and_then(crate::util::parse_fecha) else { return String::new() };
    use chrono::Datelike;
    let (a, m) = mover_mes(d.year(), d.month(), -1);
    format!("{} {a}", nombre_mes(m))
}

fn ver_bajas(ctx: Ctx) {
    if ctx.todos.with_untracked(|t| t.iter().all(|m| m.activo)) {
        return;
    }
    abrir("Dados de baja", "", move |modal| vista_bajas(ctx, modal).into_any());
}

fn vista_bajas(ctx: Ctx, modal: ModalId) -> impl IntoView {
    let modal_vacio = modal.clone();
    Effect::new(move |_| {
        if ctx.todos.with(|t| t.iter().all(|m| m.activo)) {
            modal_vacio.cerrar();
        }
    });
    let filas = move || {
        let mut lista: Vec<Miembro> = ctx.todos.with(|t| t.iter().filter(|m| !m.activo).cloned().collect());
        ordenar_miembros(&mut lista);
        lista
            .into_iter()
            .map(|m| {
                let modal = modal.clone();
                let ult = mes_baja(&m.baja_desde);
                let (m1, m2) = (m.clone(), m.clone());
                view! {
                    <tr>
                        <td>{if m.grado().is_empty() { "—".to_string() } else { m.grado().to_string() }}</td>
                        <td><a class="link-perfil" href=format!("#/perfil?id={}", m.id) on:click=move |_| modal.cerrar()>{m.nombre.clone()}</a></td>
                        <td>{if ult.is_empty() { tenue("—") } else { view! { {ult} }.into_any() }}</td>
                        <td class="acciones">
                            <button class="btn chico" on:click=move |_| reincorporar(ctx, m1.clone())>"Reincorporar"</button>
                            {ctx.admin.then(|| view! {
                                " "<button class="btn chico peligro" title="Borra al miembro y TODOS sus registros" on:click=move |_| eliminar(ctx, m2.clone())>"Eliminar"</button>
                            })}
                        </td>
                    </tr>
                }
            })
            .collect_view()
    };
    view! {
        <p class="ayuda" style="margin-top:0">"Siguen figurando en las planillas hasta el mes de su baja, con todos sus registros."</p>
        <div class="envoltorio-tabla"><table class="datos"><thead><tr><th>"Rango"</th><th>"Nombre"</th><th>"Última planilla"</th><th></th></tr></thead>
            <tbody>{filas}</tbody></table></div>
    }
}

fn reincorporar(ctx: Ctx, m: Miembro) {
    spawn_local(async move {
        match rpc_sin("dar_baja_miembro", json!({ "p_miembro": m.id, "p_baja": false })).await {
            Ok(()) => {
                aviso(format!("{} vuelve a figurar como miembro.", m.nombre));
                let _ = recargar_todos(ctx.todos).await;
            }
            Err(e) => fallo(&e),
        }
    });
}

fn eliminar(ctx: Ctx, m: Miembro) {
    spawn_local(async move {
        let msg = format!(
            "¿Eliminar a {} {} y TODOS sus registros de actividad e inactividad, de todos los meses? Desaparece también de las planillas anteriores. No se puede deshacer.",
            m.grado(),
            m.nombre
        );
        if !confirmar("Eliminar definitivamente", &msg, "Eliminar todo").await {
            return;
        }
        match de("miembros").eq("id", m.id).delete().await {
            Ok(()) => {
                aviso("Miembro eliminado definitivamente.");
                let _ = recargar_todos(ctx.todos).await;
            }
            Err(e) => fallo(&e),
        }
    });
}
