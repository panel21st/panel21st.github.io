//! Panel de administrador (Mariscal y Administrador Web): Usuarios y rangos, Logs y Habilitación de herramientas.
//!
//! Mejoras respecto del original (spec B §14):
//! - Cambiar de pestaña (o tocar un resumen) no vuelve a bajar perfiles, miembros y tropas: es local y solo
//!   actualiza la dirección.
//! - Realtime de `perfiles`: se aplica el cambio de la fila que llegó (sin re-descargar todo) y se ignoran los que
//!   solo tocan `notif_vistas_en` (cada vez que alguien abre la campanita).
//! - El rango militar se cambia con el RPC validado `cambiar_grado_miembro` (no con un update genérico).
//! - La sugerencia automática de miembro dice por qué coincide (Discord, Steam ID o nombre) y el parecido por
//!   prefijo ya no se muestra como un "✓ Coincide".
//! - Logs: filtro y color de la sección "Herramientas", búsqueda y filtro en el servidor (no solo sobre lo cargado),
//!   paginación por (creado_en, id) sin perder registros con la misma hora, y fechas con año de 4 dígitos.
//! - Habilitación: el contador de pendientes del menú ya no desaparece (el menú es reactivo).

use std::collections::{HashMap, HashSet};

use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use crate::config::{self, nombre_rango, RANGOS, RANGO_ADMIN, RANGOS_LEGION};
use crate::enlaces;
use crate::estado::{app, Ruta};
use crate::modelos::{ordenar_miembros, Log, Miembro, Perfil};
use crate::sb::realtime;
use crate::sb::rest::{de, rpc, rpc_sin};
use crate::sb::Error;
use crate::shell::actualizar_pendientes;
use crate::ui::{aviso, aviso_error, confirmar, fallo, tildado, valor, Vacio};
use crate::util::{self, fecha_corta_str, fecha_hora_corta, hace_cuanto, norm_rango, para_buscar, rango_web_de, steam_a64};

const PESTANAS_ADMIN: [(&str, &str); 4] =
    [("usuarios", "Usuarios y rangos"), ("logs", "Logs"), ("herramientas", "Habilitación de herramientas"), ("enlaces", "Enlaces de Discord")];

#[component]
pub fn Admin(pestana: &'static str, ruta: Ruta) -> impl IntoView {
    let a = app();
    if !a.es_admin() && a.mi_rango() < 7 {
        return view! { <div class="vacio">"Solo los mariscales y el Administrador Web pueden ver esta sección."</div> }.into_any();
    }
    let p = PESTANAS_ADMIN.iter().find(|x| x.0 == pestana).map(|x| x.0).filter(|x| *x != "enlaces" || a.es_admin()).unwrap_or("usuarios");
    let cuerpo = match p {
        "logs" => view! { <Logs/> }.into_any(),
        "herramientas" => view! { <Habilitacion/> }.into_any(),
        "enlaces" => view! { <Enlaces/> }.into_any(),
        _ => view! { <Usuarios ruta=ruta/> }.into_any(),
    };
    let texto = if a.es_admin() {
        "Entrás como Administrador Web: tenés todos los permisos."
    } else {
        "Como Mariscal no podés borrar ni suspender cuentas de Comandante para arriba, ni cambiar cuentas de Mariscal o Administrador Web."
    };
    view! {
        <header class="nom-cabecera admin-cab">
            <span class="nom-icono" inner_html=config::svg_icono("admin", "")></span>
            <div><h2>"Panel de administrador"</h2><p>{texto}</p></div>
        </header>
        <nav class="pestanas-vista admin-pestanas">
            {PESTANAS_ADMIN.iter().filter(|(id, _)| *id != "enlaces" || a.es_admin()).map(|(id, t)| view! { <a href=format!("#/{id}") class:activa=*id == p>{*t}</a> }).collect_view()}
        </nav>
        <div id="admin-cuerpo">{cuerpo}</div>
    }
    .into_any()
}

/// Cambia la dirección sin volver a navegar (no dispara `hashchange`).
fn reemplazar_url(hash: &str) {
    if let Ok(h) = util::window().history() {
        let _ = h.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(hash));
    }
}

// ================================================================== USUARIOS Y RANGOS

fn aprobada(p: &Perfil) -> bool {
    p.estado.is_empty() || p.estado == "aprobada"
}
fn cuenta_txt(p: &Perfil) -> String {
    match p.discord_usuario.as_deref().filter(|s| !s.is_empty()) {
        Some(u) => format!("@{u}"),
        None => "sin Discord".into(),
    }
}
fn nombre_cuenta(p: &Perfil) -> String {
    p.discord_nombre.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| p.nombre.clone())
}

fn avatar_cuenta(p: &Perfil, clase: &'static str) -> AnyView {
    match p.avatar_seguro() {
        Some(u) => view! { <span class=format!("avatar {clase} con-foto-discord")><img src=u alt=""/></span> }.into_any(),
        None => {
            let base = p.discord_nombre.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| p.nombre.clone());
            let ini = base.trim().chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into());
            view! { <span class=format!("avatar {clase}")>{ini}</span> }.into_any()
        }
    }
}

fn celda_cuenta(p: &Perfil, yo: bool) -> impl IntoView {
    let discord = if p.sin_discord() {
        view! { <small class="usr-sin-discord" title="La próxima vez que entre le va a pedir vincular su Discord">"⚠ Falta vincular Discord"</small> }.into_any()
    } else {
        view! {
            <small title=format!("Discord ID {}", p.discord_id.clone().unwrap_or_default())>
                <span class="usr-ok">"✓"</span>{format!(" @{}", p.discord_usuario.clone().unwrap_or_default())}
            </small>
        }
        .into_any()
    };
    view! {
        <div class="usr-cuenta">{avatar_cuenta(p, "chico")}<div class="usr-cuenta-txt">
            <strong>{nombre_cuenta(p)}{yo.then(|| view! { " "<span class="etiqueta">"vos"</span> })}</strong>
            {discord}
        </div></div>
    }
}

fn steam_html(s: Option<&str>) -> AnyView {
    let s = s.map(str::trim).unwrap_or("");
    if s.is_empty() {
        return view! { <span class="tenue">"No declaró"</span> }.into_any();
    }
    match steam_a64(s) {
        Some(s64) => view! {
            <a class="mono" href=format!("https://steamcommunity.com/profiles/{s64}") target="_blank" rel="noopener noreferrer" title="Abrir el perfil de Steam">{format!("{s} ↗")}</a>
        }
        .into_any(),
        None => view! { <span class="mono">{s.to_string()}</span> }.into_any(),
    }
}

fn identidad(p: &Perfil, con_id: bool) -> impl IntoView {
    let discord = if p.sin_discord() {
        view! { <b class="usr-sin-discord">"⚠ Sin Discord vinculado"</b> }.into_any()
    } else {
        let id = p.discord_id.clone().unwrap_or_default();
        view! {
            <small>{format!("@{}", p.discord_usuario.clone().unwrap_or_default())}{con_id.then(|| view! { " · "<span class="mono" title="Discord ID">{id.clone()}</span> })}</small>
            <b class="chip-discord-ok">"✓ Discord verificado"</b>
        }
        .into_any()
    };
    view! {
        <div class="pend-id">{avatar_cuenta(p, "grande")}
            <div class="pend-id-txt"><strong>{nombre_cuenta(p)}</strong>{discord}</div>
            <span class="pend-fecha" title=fecha_hora_corta(&p.creado_en)>{format!("Se registró {}", hace_cuanto(&p.creado_en))}</span>
        </div>
    }
}

fn declarado(p: &Perfil) -> impl IntoView {
    let o = |v: &Option<String>| v.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| "—".into());
    view! {
        <dl class="pend-decl">
            <div><dt>"Rango que declaró"</dt><dd>{o(&p.decl_grado)}</dd></div>
            <div><dt>"Nombre de clon"</dt><dd>{o(&p.decl_clon)}</dd></div>
            <div><dt>"Nombre Jedi"</dt><dd>{match p.decl_jedi.clone().filter(|s| !s.is_empty()) {
                Some(j) => j.into_any(),
                None => view! { <span class="tenue">"No tiene"</span> }.into_any(),
            }}</dd></div>
            <div><dt>"Steam ID"</dt><dd>{steam_html(p.decl_steam.as_deref())}</dd></div>
        </dl>
    }
}

/// Miembro elegido en una tarjeta de pendientes.
#[derive(Clone, Debug, PartialEq)]
enum Sel {
    Ninguno,
    Nuevo,
    Id(i64),
}

#[derive(Clone, Debug, PartialEq)]
struct Eleccion {
    miembro: Sel,
    grado: String,
    elite: String,
    /// Sugerencia automática: (id, criterio, confiable).
    sugerido: Option<(i64, &'static str, bool)>,
}

/// Estado compartido de la vista (todo `Copy`).
#[derive(Clone, Copy)]
struct U {
    perfiles: RwSignal<Vec<Perfil>>,
    /// Todos los miembros (también los dados de baja, para encontrar el vinculado).
    miembros: RwSignal<Vec<Miembro>>,
    /// Miembros activos, ordenados.
    activos: Memo<Vec<Miembro>>,
    /// Tropas activas, ordenadas (`tropa = true`).
    tropas: RwSignal<Vec<Miembro>>,
    pestana: RwSignal<&'static str>,
    texto: RwSignal<String>,
    sin_dc: RwSignal<bool>,
    susp: RwSignal<bool>,
    /// Se incrementa para que los selects vuelvan al valor guardado (tras un error o una cancelación).
    rev: RwSignal<u32>,
    elegidos: RwSignal<HashMap<String, Eleccion>>,
    soy_admin: bool,
}

impl U {
    fn perfil(&self, id: &str) -> Option<Perfil> {
        self.perfiles.try_with_untracked(|ps| ps.iter().find(|p| p.id == id).cloned()).flatten()
    }
    fn miembro(&self, id: Option<i64>) -> Option<Miembro> {
        let id = id?;
        self.miembros.try_with_untracked(|ms| ms.iter().find(|m| m.id == id).cloned()).flatten()
    }
    fn candidato(&self, id: i64) -> Option<Miembro> {
        self.activos
            .try_with_untracked(|l| l.iter().find(|m| m.id == id).cloned())
            .flatten()
            .or_else(|| self.tropas.try_with_untracked(|l| l.iter().find(|m| m.id == id).cloned()).flatten())
    }
    fn reemplazar(&self, p: Perfil) {
        self.perfiles.update(|ps| match ps.iter_mut().find(|x| x.id == p.id) {
            Some(x) => *x = p,
            None => ps.push(p),
        });
    }
    fn revertir(&self) {
        self.rev.update(|r| *r += 1);
    }
    fn intocable(&self, p: &Perfil) -> bool {
        !self.soy_admin && (p.id == app().mi_perfil_id() || p.rango >= 7)
    }
    fn suspendible(&self, p: &Perfil) -> bool {
        p.id != app().mi_perfil_id() && p.rango < RANGO_ADMIN && (self.soy_admin || p.rango < 6)
    }
    fn borrable(&self, p: &Perfil) -> bool {
        p.id != app().mi_perfil_id() && (self.soy_admin || !aprobada(p) || p.rango < 6)
    }
    fn ir(&self, pestana: &'static str, filtro: Option<&str>) {
        self.pestana.set(pestana);
        if pestana == "cuentas" {
            self.sin_dc.set(filtro == Some("sindiscord"));
            self.susp.set(filtro == Some("suspendidas"));
        }
        reemplazar_url(&format!("#/usuarios?ver={pestana}{}", filtro.map(|f| format!("&filtro={f}")).unwrap_or_default()));
    }
}

async fn cargar_usuarios(u: U) -> Result<(), Error> {
    let (p, m, t) = futures::join!(crate::api::listar_perfiles(), crate::api::listar_miembros(), crate::api::listar_tropas());
    let (p, m) = (p?, m?);
    let mut t: Vec<Miembro> = t.unwrap_or_default().into_iter().filter(|x| x.activo).collect();
    ordenar_miembros(&mut t);
    u.miembros.try_set(m);
    u.tropas.try_set(t);
    u.perfiles.try_set(p);
    Ok(())
}

/// Aplica un cambio de realtime de `perfiles` sin re-descargar todo. Devuelve false si no se pudo interpretar.
fn aplicar_cambio(u: U, c: &realtime::Cambio) -> bool {
    if c.tipo == "DELETE" {
        let Some(id) = c.viejo.get("id").and_then(|v| v.as_str()).map(String::from) else { return false };
        if u.perfiles.with_untracked(|ps| ps.iter().any(|p| p.id == id)) {
            u.perfiles.update(|ps| ps.retain(|p| p.id != id));
        }
        return true;
    }
    let Ok(nuevo) = serde_json::from_value::<Perfil>(c.nuevo.clone()) else { return false };
    if nuevo.id.is_empty() {
        return false;
    }
    let igual = u.perfiles.with_untracked(|ps| {
        ps.iter().find(|p| p.id == nuevo.id).map(|p| {
            let mut x = p.clone();
            x.notif_vistas_en = nuevo.notif_vistas_en.clone();
            x == nuevo
        })
    });
    match igual {
        // Solo cambió cuándo vio las notificaciones: nada que mostrar.
        Some(true) => {
            u.perfiles.update_untracked(|ps| {
                if let Some(p) = ps.iter_mut().find(|p| p.id == nuevo.id) {
                    p.notif_vistas_en = nuevo.notif_vistas_en.clone();
                }
            });
        }
        _ => u.reemplazar(nuevo),
    }
    true
}

#[component]
fn Usuarios(ruta: Ruta) -> impl IntoView {
    let a = app();
    let perfiles = RwSignal::new(Vec::<Perfil>::new());
    let miembros = RwSignal::new(Vec::<Miembro>::new());
    let activos = Memo::new(move |_| {
        let mut l: Vec<Miembro> = miembros.with(|m| m.iter().filter(|x| x.activo).cloned().collect());
        ordenar_miembros(&mut l);
        l
    });
    let filtro = ruta.param("filtro");
    let u = U {
        perfiles,
        miembros,
        activos,
        tropas: RwSignal::new(vec![]),
        pestana: RwSignal::new(""),
        texto: RwSignal::new(String::new()),
        sin_dc: RwSignal::new(filtro.as_deref() == Some("sindiscord")),
        susp: RwSignal::new(filtro.as_deref() == Some("suspendidas")),
        rev: RwSignal::new(0),
        elegidos: RwSignal::new(HashMap::new()),
        soy_admin: a.es_admin(),
    };
    let estado = RwSignal::new(None::<Result<(), String>>);
    let pedida = ruta.param("ver");
    spawn_local(async move {
        let r = cargar_usuarios(u).await;
        if let Err(e) = &r {
            fallo(e);
        }
        if r.is_ok() {
            let hay_pend = u.perfiles.with_untracked(|ps| ps.iter().any(|p| p.estado == "pendiente"));
            let p = match pedida.as_deref() {
                Some("cuentas") => "cuentas",
                Some("pendientes") => "pendientes",
                Some("datos") => "datos",
                Some("rechazadas") => "rechazadas",
                _ if hay_pend => "pendientes",
                _ => "cuentas",
            };
            u.pestana.try_set(p);
        }
        estado.try_set(Some(r.map_err(|e| e.mensaje)));
    });

    // Si alguien se registra, manda sus datos o lo cambia otro admin, aparece solo.
    let sub = realtime::suscribir(&["perfiles"], move |c| {
        if !aplicar_cambio(u, c) {
            spawn_local(async move {
                if let Ok(p) = crate::api::listar_perfiles().await {
                    u.perfiles.try_set(p);
                }
            });
        }
    });
    on_cleanup(move || realtime::cancelar(sub));

    move || match estado.get() {
        None => view! { <Vacio texto="Cargando…"/> }.into_any(),
        Some(Err(e)) => view! { <Vacio texto=format!("No se pudieron cargar las cuentas: {e}")/> }.into_any(),
        Some(Ok(())) => view! {
            <Resumen u=u/>
            <div class="pestanas-vista" id="usr-pestanas"><Pestanas u=u/></div>
            <div id="usr-cuerpo">
                {move || match u.pestana.get() {
                    "pendientes" => view! { <Pendientes u=u/> }.into_any(),
                    "datos" => view! { <CompletandoDatos u=u/> }.into_any(),
                    "rechazadas" => view! { <Rechazadas u=u/> }.into_any(),
                    _ => view! { <Cuentas u=u/> }.into_any(),
                }}
            </div>
        }
        .into_any(),
    }
}

#[component]
fn Resumen(u: U) -> impl IntoView {
    let tile = move |n: usize, txt: &'static str, ver: &'static str, clase: &'static str, filtro: Option<&'static str>| {
        let href = format!("#/usuarios?ver={ver}{}", filtro.map(|f| format!("&filtro={f}")).unwrap_or_default());
        view! {
            <a class=format!("usr-tile {clase}") href=href on:click=move |e: ev::MouseEvent| { e.prevent_default(); u.ir(ver, filtro); }>
                <span class="usr-tile-n">{n}</span><span class="usr-tile-t">{txt}</span>
            </a>
        }
    };
    view! {
        <div class="usr-resumen" id="usr-resumen">
            {move || u.perfiles.with(|ps| {
                let cuentas: Vec<&Perfil> = ps.iter().filter(|p| aprobada(p)).collect();
                let pend = ps.iter().filter(|p| p.estado == "pendiente").count();
                let sin_dc = cuentas.iter().filter(|p| p.sin_discord()).count();
                let susp = cuentas.iter().filter(|p| p.suspendida).count();
                let datos = ps.iter().filter(|p| p.estado == "datos").count();
                let rech = ps.iter().filter(|p| p.estado == "rechazada").count();
                view! {
                    {tile(cuentas.len(), "Cuentas activas", "cuentas", "", None)}
                    {tile(pend, "Esperando aprobación", "pendientes", if pend > 0 { "alerta" } else { "" }, None)}
                    {tile(sin_dc, "Sin Discord vinculado", "cuentas", if sin_dc > 0 { "amarillo" } else { "" }, Some("sindiscord"))}
                    {(susp > 0).then(|| tile(susp, "Suspendidas", "cuentas", "alerta", Some("suspendidas")))}
                    {tile(datos, "Completando sus datos", "datos", "", None)}
                    {tile(rech, "Rechazadas", "rechazadas", "", None)}
                }
            })}
        </div>
    }
}

#[component]
fn Pestanas(u: U) -> impl IntoView {
    let tab = move |id: &'static str, txt: &'static str, n: Box<dyn Fn() -> usize + Send + Sync>| {
        let n = std::sync::Arc::new(n);
        let n2 = n.clone();
        view! {
            <a href=format!("#/usuarios?ver={id}") class:activa=move || u.pestana.get() == id
                on:click=move |e: ev::MouseEvent| { e.prevent_default(); u.ir(id, None); }>
                {txt}" "<span class="etiqueta" class:admin={move || id == "pendientes" && n2() > 0}>{move || n()}</span>
            </a>
        }
    };
    let contar = move |f: fn(&Perfil) -> bool| -> Box<dyn Fn() -> usize + Send + Sync> { Box::new(move || u.perfiles.with(|ps| ps.iter().filter(|p| f(p)).count())) };
    view! {
        {tab("pendientes", "Pendientes de aprobación", contar(|p| p.estado == "pendiente"))}
        {tab("cuentas", "Cuentas", contar(aprobada))}
        {tab("datos", "Completando datos", contar(|p| p.estado == "datos"))}
        {tab("rechazadas", "Rechazadas", contar(|p| p.estado == "rechazada"))}
    }
}

// ------------------------------------------------------------------ pestaña Cuentas

#[component]
fn Cuentas(u: U) -> impl IntoView {
    let yo = app().mi_perfil_id();
    // Ids visibles, en orden (rango desc, nombre). Las filas se mantienen al filtrar: solo se agregan o quitan.
    let ids = move || {
        let q = para_buscar(u.texto.get().trim());
        let (sin_dc, susp) = (u.sin_dc.get(), u.susp.get());
        let mut l: Vec<Perfil> = u.perfiles.with(|ps| {
            ps.iter()
                .filter(|p| aprobada(p))
                .filter(|p| !sin_dc || p.sin_discord())
                .filter(|p| !susp || p.suspendida)
                .filter(|p| {
                    if q.is_empty() {
                        return true;
                    }
                    let m = u.miembros.with(|ms| ms.iter().find(|m| Some(m.id) == p.miembro_id).cloned());
                    let txt = [
                        p.nombre.clone(),
                        p.discord_nombre.clone().unwrap_or_default(),
                        p.discord_usuario.clone().unwrap_or_default(),
                        m.as_ref().map(|m| m.nombre.clone()).unwrap_or_default(),
                        m.as_ref().map(|m| m.grado().to_string()).unwrap_or_default(),
                        nombre_rango(p.rango),
                    ]
                    .join(" ");
                    para_buscar(&txt).contains(&q)
                })
                .cloned()
                .collect()
        });
        l.sort_by(|a, b| b.rango.cmp(&a.rango).then_with(|| a.nombre.cmp(&b.nombre)));
        l.into_iter().map(|p| p.id).collect::<Vec<_>>()
    };
    let vacio = move || ids().is_empty();
    view! {
        <div class="usr-barra">
            <input class="entrada" id="usr-buscar" type="search" placeholder="Buscar por nombre, Discord o miembro…"
                prop:value=move || u.texto.get() on:input=move |e| u.texto.set(valor(&e))/>
            <label class="usr-check"><input type="checkbox" id="usr-sindc" prop:checked=move || u.sin_dc.get() on:change=move |e| u.sin_dc.set(tildado(&e))/>" Solo las que no vincularon Discord"</label>
            <label class="usr-check"><input type="checkbox" id="usr-susp" prop:checked=move || u.susp.get() on:change=move |e| u.susp.set(tildado(&e))/>" Solo suspendidas"</label>
        </div>
        <div class="envoltorio-tabla"><table class="datos usr-tabla">
            <thead><tr>
                <th data-ancho-min="230" data-sin-cortar="">"Cuenta"</th><th>"Rango web"</th><th>"Rango militar"</th><th>"Miembro vinculado"</th><th>"Registrada"</th><th></th>
            </tr></thead>
            <tbody id="cuerpo-usuarios">
                <For each=ids key=|id| id.clone() let:id>
                    <FilaCuenta u=u id=id yo=yo.clone()/>
                </For>
            </tbody>
        </table></div>
        <p class="vacio-chico" id="usr-sin-resultados" hidden=move || !vacio()>"No hay cuentas que coincidan con la búsqueda."</p>
        <details class="usr-ayuda"><summary>"¿Cómo funcionan los rangos y las cuentas?"</summary>
            <ul>
                <li>"Cada cuenta va vinculada a su miembro de la legión (élites y de Sargento para arriba). Un miembro solo puede tener una cuenta."</li>
                <li>"El "<strong>"rango web"</strong>" es automático: sale del rango militar y cambia solo cuando asciende. Si le fijás uno a mano, queda fijo; para volver a lo automático elegí \"Automático\"."</li>
                <li>"El "<strong>"rango militar"</strong>" que cambies acá es el de su ficha en Miembros de la legión."</li>
                <li><strong>"Suspender"</strong>" le saca a la cuenta el acceso a todo el panel: al entrar le aparece que su cuenta está suspendida. Su miembro sigue en la legión y en las planillas. Con "<strong>"Reactivar"</strong>" vuelve a entrar como antes."</li>
                <li>"Borrar una cuenta solo le saca el acceso al panel: el miembro de la legión no se borra, queda sin cuenta."</li>
                {(!u.soy_admin).then(|| view! {
                    <li>"Como "<strong>"Mariscal"</strong>" podés aprobar, rechazar, vincular y cambiar rangos, pero no borrar ni suspender cuentas de Comandante para arriba, ni cambiar cuentas de Mariscal o Administrador Web (tampoco la tuya). Eso lo hace el Administrador Web."</li>
                })}
            </ul>
        </details>
    }
}

#[component]
fn FilaCuenta(u: U, id: String, yo: String) -> impl IntoView {
    let ocupado = RwSignal::new(false);
    let id2 = id.clone();
    move || {
        u.rev.track();
        let Some(p) = u.perfiles.with(|ps| ps.iter().find(|x| x.id == id2).cloned()) else { return ().into_any() };
        let m = u.miembros.with(|ms| ms.iter().find(|x| Some(x.id) == p.miembro_id).cloned());
        let intocable = u.intocable(&p);
        let manual = p.rango_manual || p.rango >= RANGO_ADMIN;

        // Rango web
        let mut ops_rango: Vec<AnyView> = vec![];
        if let Some(m) = &m {
            let auto = rango_web_de(m.grado(), m.elite());
            ops_rango.push(view! { <option value="auto" selected=!manual>{format!("Automático · {}", nombre_rango(auto))}</option> }.into_any());
        }
        for (n, t) in RANGOS.iter().enumerate().skip(1) {
            let n = n as i32;
            let sel = (m.is_none() || manual) && n == p.rango;
            let txt = format!("{n} · {t}{}", if m.is_some() { " (a mano)" } else { "" });
            ops_rango.push(view! { <option value=n.to_string() selected=sel disabled={!u.soy_admin && n >= 7}>{txt}</option> }.into_any());
        }
        let pid = p.id.clone();
        let rango_web = view! {
            <select class="entrada" style="height:32px;max-width:220px" disabled=intocable
                on:change=move |e| cambiar_rango_web(u, pid.clone(), valor(&e))>{ops_rango}</select>
        };

        // Rango militar
        let pid = p.id.clone();
        let rango_mil = match &m {
            Some(m) => {
                let g = norm_rango(m.grado());
                let ops = util::rangos_desc().map(|r| view! { <option value=r selected=norm_rango(r) == g>{r}</option> }).collect_view();
                view! {
                    <select class="entrada" style="height:32px;max-width:110px" disabled=intocable
                        on:change=move |e| cambiar_grado(u, pid.clone(), valor(&e))>{ops}</select>
                }
                .into_any()
            }
            None => view! { <span class="tenue">"—"</span> }.into_any(),
        };

        // Miembro vinculado
        let ops_m = u.activos.with(|l| {
            l.iter()
                .map(|x| {
                    let otro = u.perfiles.with(|ps| ps.iter().find(|o| o.id != p.id && o.miembro_id == Some(x.id)).map(|o| o.nombre.clone()));
                    let txt = format!("{} {}{}", x.grado(), x.nombre, otro.as_ref().map(|o| format!(" — cuenta {o}")).unwrap_or_default());
                    view! { <option value=x.id.to_string() selected=p.miembro_id == Some(x.id) disabled=otro.is_some()>{txt}</option> }
                })
                .collect_view()
        });
        let pid = p.id.clone();
        let vinculo = view! {
            <select class="entrada" style="height:32px;max-width:240px" disabled=intocable
                on:change={move |e| vincular(u, pid.clone(), valor(&e).parse::<i64>().ok())}>
                <option value="" selected=p.miembro_id.is_none()>"— Sin vincular —"</option>
                {ops_m}
            </select>
        };

        // Acciones
        let suspender = u.suspendible(&p).then(|| {
            let (pid, susp) = (p.id.clone(), p.suspendida);
            let (txt, title) = if susp { ("Reactivar", "Devolverle el acceso al panel") } else { ("Suspender", "Sacarle el acceso a todo el panel") };
            view! { <button class="btn chico" title=title disabled=move || ocupado.get() on:click=move |_| suspender_cuenta(u, pid.clone(), !susp, ocupado)>{txt}</button> }
        });
        let borrar = u.borrable(&p).then(|| {
            let pid = p.id.clone();
            view! { <button class="btn chico peligro" title="Borrar la cuenta" on:click=move |_| borrar_cuenta(u, pid.clone())>"Borrar"</button> }
        });
        let susp_etq = p.suspendida.then(|| {
            let t = p.suspendida_en.as_deref().map(|f| format!("Desde el {}", fecha_hora_corta(f))).unwrap_or_default();
            view! { <span class="etiqueta usr-etq-susp" title=t>"⛔ Suspendida"</span> }
        });
        view! {
            <tr class:usr-suspendida=p.suspendida>
                <td>{celda_cuenta(&p, p.id == yo)}{susp_etq}</td>
                <td>{rango_web}</td>
                <td>{rango_mil}</td>
                <td>{vinculo}</td>
                <td style="color:var(--texto-2)" title=fecha_hora_corta(&p.creado_en)>{fecha_corta_str(&p.creado_en)}</td>
                <td class="usr-acciones">{suspender}" "{borrar}</td>
            </tr>
        }
        .into_any()
    }
}

/// Si la cuenta es la propia, se vuelve a leer la sesión (rango y vínculo pueden haber cambiado).
fn si_soy_yo(id: &str) {
    if id == app().mi_perfil_id() {
        spawn_local(crate::shell::comprobar_sesion(false));
    }
}

fn vincular(u: U, id: String, nuevo: Option<i64>) {
    let Some(p) = u.perfil(&id) else { return };
    spawn_local(async move {
        let r = de("perfiles").eq("id", &id).update::<Perfil, _>(&json!({ "miembro_id": nuevo })).await;
        match r {
            Ok(mut v) => {
                match v.pop() {
                    Some(nuevo_p) => u.reemplazar(nuevo_p),
                    None => {
                        let mut x = p.clone();
                        x.miembro_id = nuevo;
                        u.reemplazar(x);
                    }
                }
                match nuevo.and_then(|n| u.miembro(Some(n))) {
                    Some(m) => aviso(format!("{} quedó vinculada a {}.", p.nombre, m.nombre)),
                    None => aviso(format!("{} quedó sin vincular.", p.nombre)),
                }
                si_soy_yo(&id);
            }
            Err(e) => {
                fallo(&e);
                u.revertir();
            }
        }
    });
}

fn cambiar_grado(u: U, id: String, grado: String) {
    let Some(p) = u.perfil(&id) else { return };
    let Some(m) = u.miembro(p.miembro_id) else { return };
    if !util::es_de_legion(&grado, m.elite()) {
        aviso_error("En la Legión solo hay élites o de Sargento (SGT) para arriba. Para un rango más bajo, primero marcale la élite en Miembros de la legión.");
        u.revertir();
        return;
    }
    spawn_local(async move {
        match rpc::<Miembro>("cambiar_grado_miembro", json!({ "p_miembro": m.id, "p_grado": grado })).await {
            Ok(nuevo) => {
                u.miembros.update(|ms| {
                    if let Some(x) = ms.iter_mut().find(|x| x.id == nuevo.id) {
                        *x = nuevo.clone();
                    }
                });
                // El rango web automático cambia solo en la base.
                if let Ok(ps) = crate::api::listar_perfiles().await {
                    u.perfiles.try_set(ps);
                }
                aviso(format!("{}: rango militar {grado}.", m.nombre));
                si_soy_yo(&id);
            }
            Err(e) => {
                fallo(&e);
                u.revertir();
            }
        }
    });
}

fn cambiar_rango_web(u: U, id: String, v: String) {
    let Some(p) = u.perfil(&id) else { return };
    let auto = v == "auto";
    let nuevo: Option<i32> = if auto { None } else { v.parse().ok() };
    if !auto && nuevo.is_none() {
        return;
    }
    let m = u.miembro(p.miembro_id);
    let final_ = match (nuevo, &m) {
        (Some(n), _) => n,
        (None, Some(m)) => rango_web_de(m.grado(), m.elite()),
        (None, None) => 1,
    };
    let admins = u.perfiles.with_untracked(|ps| ps.iter().filter(|x| aprobada(x) && x.rango >= RANGO_ADMIN).count());
    if p.rango >= RANGO_ADMIN && final_ < RANGO_ADMIN && admins <= 1 {
        aviso_error(format!("Tiene que quedar al menos una cuenta con {}.", nombre_rango(RANGO_ADMIN)));
        u.revertir();
        return;
    }
    spawn_local(async move {
        if p.id == app().mi_perfil_id()
            && final_ < RANGO_ADMIN
            && !confirmar(
                "Quitarte el rango",
                &format!("Vas a dejar de tener {} y perderás acceso a esta sección.", nombre_rango(RANGO_ADMIN)),
                "Continuar",
            )
            .await
        {
            u.revertir();
            return;
        }
        let cuerpo = match nuevo {
            None => json!({ "rango": 1, "rango_manual": false }),
            Some(n) => json!({ "rango": n, "rango_manual": true }),
        };
        match de("perfiles").eq("id", &id).update::<Perfil, _>(&cuerpo).await {
            Ok(mut v) => {
                let x = v.pop().unwrap_or_else(|| {
                    let mut x = p.clone();
                    x.rango = final_;
                    x.rango_manual = !auto;
                    x
                });
                aviso(format!("{}: {}{}.", x.nombre, nombre_rango(x.rango), if auto { " (automático)" } else { " (fijado a mano)" }));
                u.reemplazar(x);
                si_soy_yo(&id);
            }
            Err(e) => {
                fallo(&e);
                u.revertir();
            }
        }
    });
}

fn suspender_cuenta(u: U, id: String, suspender: bool, ocupado: RwSignal<bool>) {
    let Some(p) = u.perfil(&id) else { return };
    spawn_local(async move {
        if suspender
            && !confirmar(
                "Suspender cuenta",
                &format!(
                    "¿Suspender la cuenta de {} ({})? Pierde el acceso a todo el panel y al entrar le va a aparecer que su cuenta está suspendida. Su miembro sigue en la legión y en las planillas. La podés reactivar cuando quieras.",
                    p.nombre,
                    cuenta_txt(&p)
                ),
                "Suspender",
            )
            .await
        {
            return;
        }
        ocupado.try_set(true);
        match rpc_sin("suspender_cuenta", json!({ "p_perfil": id, "p_suspender": suspender })).await {
            Ok(()) => {
                let mut x = u.perfil(&id).unwrap_or(p.clone());
                x.suspendida = suspender;
                x.suspendida_en = suspender.then(|| util::ahora_utc().to_rfc3339());
                u.reemplazar(x);
                aviso(if suspender { format!("Cuenta de {} suspendida.", p.nombre) } else { format!("Cuenta de {} reactivada.", p.nombre) });
            }
            Err(e) => fallo(&e),
        }
        ocupado.try_set(false);
    });
}

fn borrar_cuenta(u: U, id: String) {
    let Some(p) = u.perfil(&id) else { return };
    spawn_local(async move {
        let txt = format!(
            "¿Borrar la cuenta de {} ({})? No se puede deshacer. El miembro de la legión no se borra (queda sin cuenta), pero sí se borran los temas y comentarios del foro y los avisos de inactividad que cargó esa cuenta.",
            p.nombre,
            cuenta_txt(&p)
        );
        if !confirmar("Borrar cuenta", &txt, "Borrar").await {
            return;
        }
        match rpc_sin("borrar_cuenta", json!({ "p_perfil": id })).await {
            Ok(()) => {
                u.perfiles.update(|ps| ps.retain(|x| x.id != id));
                aviso(format!("Cuenta de {} borrada.", p.nombre));
                actualizar_pendientes();
            }
            Err(e) => fallo(&e),
        }
    });
}

fn cambiar_estado(u: U, id: String, estado: &'static str, pregunta: Option<(String, &'static str)>, ok: String) {
    let Some(p) = u.perfil(&id) else { return };
    spawn_local(async move {
        if let Some((txt, titulo)) = pregunta {
            if !confirmar(titulo, &txt, "Rechazar").await {
                return;
            }
        }
        match de("perfiles").eq("id", &id).update::<Perfil, _>(&json!({ "estado": estado })).await {
            Ok(mut v) => {
                let x = v.pop().unwrap_or_else(|| {
                    let mut x = p.clone();
                    x.estado = estado.to_string();
                    x
                });
                u.reemplazar(x);
                aviso(ok);
                actualizar_pendientes();
            }
            Err(e) => fallo(&e),
        }
    });
}

// ------------------------------------------------------------------ pestaña Pendientes de aprobación

/// Minúsculas, sin acentos, solo `[a-z0-9]`.
fn norm_nombre(s: &str) -> String {
    util::nombre_plano(s)
}

/// Sugerencia de miembro para una cuenta: (miembro, criterio, confiable). Entre los candidatos libres.
fn sugerido(u: &U, p: &Perfil) -> Option<(Miembro, &'static str, bool)> {
    let ocupados: HashSet<i64> = u.perfiles.with_untracked(|ps| ps.iter().filter(|x| x.id != p.id && aprobada(x)).filter_map(|x| x.miembro_id).collect());
    let libres: Vec<Miembro> = u
        .activos
        .get_untracked()
        .into_iter()
        .chain(u.tropas.get_untracked())
        .filter(|m| !ocupados.contains(&m.id))
        .collect();
    // 1. Discord
    let dn = |s: &str| s.trim().trim_start_matches('@').to_lowercase();
    let claves: Vec<String> = [&p.discord_id, &p.discord_usuario, &p.decl_discord].iter().filter_map(|x| x.as_deref()).map(dn).filter(|s| !s.is_empty()).collect();
    if let Some(m) = libres.iter().find(|m| {
        let d = dn(m.discord_id.as_deref().unwrap_or(""));
        !d.is_empty() && claves.contains(&d)
    }) {
        return Some((m.clone(), "Discord", true));
    }
    // 2. Steam
    if let Some(s64) = p.decl_steam.as_deref().and_then(steam_a64) {
        if let Some(m) = libres.iter().find(|m| m.steam_id64.as_deref() == Some(s64.as_str()) || m.steam_id.as_deref().and_then(steam_a64).as_deref() == Some(s64.as_str())) {
            return Some((m.clone(), "Steam ID", true));
        }
    }
    // 3. Nombre (primero el de clon declarado, después el de la cuenta)
    for nombre in [p.decl_clon.clone().unwrap_or_default(), p.nombre.clone()] {
        let n = norm_nombre(&nombre);
        if n.is_empty() {
            continue;
        }
        if let Some(m) = libres.iter().find(|m| norm_nombre(&m.nombre) == n || norm_nombre(m.nombre_iconico.as_deref().unwrap_or("")) == n) {
            return Some((m.clone(), "nombre", true));
        }
        if n.chars().count() >= 4 {
            if let Some(m) = libres.iter().find(|m| {
                let x = norm_nombre(&m.nombre);
                !x.is_empty() && (x.starts_with(&n) || n.starts_with(&x))
            }) {
                return Some((m.clone(), "nombre parecido", false));
            }
        }
    }
    None
}

/// Rango que se propone: el del miembro; si es una tropa o nuevo, el que declaró (porque ascendió).
fn grado_propuesto(p: &Perfil, m: Option<&Miembro>) -> String {
    match m {
        Some(m) if !m.tropa => m.grado().to_string(),
        _ => {
            let d = p.decl_grado.clone().unwrap_or_default();
            if RANGOS_LEGION.contains(&d.as_str()) {
                d
            } else {
                m.map(|m| m.grado().to_string()).unwrap_or_default()
            }
        }
    }
}

fn eleccion_inicial(u: &U, p: &Perfil) -> Eleccion {
    let s = sugerido(u, p);
    let m = s.as_ref().map(|x| &x.0);
    Eleccion {
        miembro: match (m, p.decl_clon.as_deref().map(str::trim).filter(|c| !c.is_empty())) {
            (Some(m), _) => Sel::Id(m.id),
            (None, Some(_)) => Sel::Nuevo,
            _ => Sel::Ninguno,
        },
        grado: grado_propuesto(p, m),
        elite: m.map(|m| m.elite().to_string()).unwrap_or_default(),
        sugerido: s.as_ref().map(|(m, c, ok)| (m.id, *c, *ok)),
    }
}

#[component]
fn Pendientes(u: U) -> impl IntoView {
    // Una tarjeta por cuenta; se rehace solo si cambió esa cuenta (así no se pierde lo que se está eligiendo).
    let lista = move || {
        let mut l: Vec<Perfil> = u.perfiles.with(|ps| ps.iter().filter(|p| p.estado == "pendiente").cloned().collect());
        l.sort_by(|a, b| a.creado_en.cmp(&b.creado_en));
        l
    };
    move || {
        if lista().is_empty() {
            return view! {
                <div class="usr-vacio"><span>"✓"</span><strong>"No hay cuentas esperando aprobación"</strong>
                    <p>"Cuando alguien se registre con Discord y mande sus datos, aparece acá (y en el menú se ve un número)."</p></div>
            }
            .into_any();
        }
        view! {
            <p class="ayuda usr-intro">"Estas cuentas ya vincularon su Discord y mandaron sus datos. Revisá lo que declararon, confirmá a qué miembro de la legión corresponde cada una y su rango, y aprobalas. Si el rango no coincide, se actualiza en Miembros de la legión."</p>
            <For each=lista key=|p| serde_json::to_string(p).unwrap_or_default() let:p>
                <TarjetaPendiente u=u p=p/>
            </For>
        }
        .into_any()
    }
}

#[component]
fn TarjetaPendiente(u: U, p: Perfil) -> impl IntoView {
    let id = p.id.clone();
    if !u.elegidos.with_untracked(|e| e.contains_key(&id)) {
        let e = eleccion_inicial(&u, &p);
        u.elegidos.update_untracked(|m| {
            m.insert(id.clone(), e);
        });
    }
    let ocupado = RwSignal::new(false);
    let pid = id.clone();
    let d = Memo::new(move |_| u.elegidos.with(|m| m.get(&pid).cloned()));
    let pid = id.clone();
    let cambiar = move |f: Box<dyn FnOnce(&mut Eleccion)>| {
        u.elegidos.update(|m| {
            if let Some(e) = m.get_mut(&pid) {
                f(e);
            }
        });
    };
    let p_ap = p.clone();
    let aprobacion = move || {
        let Some(d) = d.get() else { return ().into_any() };
        let p = p_ap.clone();
        let m = match d.miembro {
            Sel::Id(id) => u.candidato(id),
            _ => None,
        };
        let valido = d.grado.is_empty() || util::es_de_legion(&d.grado, &d.elite);
        let permiso = if d.grado.is_empty() { "—".to_string() } else { nombre_rango(rango_web_de(&d.grado, &d.elite)) };
        let nota = match (&d.miembro, &m) {
            (Sel::Nuevo, _) => view! { <p class="pend-nota nuevo">"No lo encontré en la legión: al aprobar se agrega como miembro nuevo con lo que declaró."</p> }.into_any(),
            (_, Some(m)) => match d.sugerido.filter(|s| s.0 == m.id) {
                Some((_, criterio, true)) => view! {
                    <p class="pend-nota ok">"✓ Coincide con "<b>{m.nombre_completo()}</b>{m.tropa.then_some(" (está en tropas)")}{format!(" (por {criterio}).")}</p>
                }
                .into_any(),
                Some((_, _, false)) => view! {
                    <p class="pend-nota">"Parecido a "<b>{m.nombre_completo()}</b>{m.tropa.then_some(" (está en tropas)")}" (por nombre parecido): revisá que sea la persona correcta."</p>
                }
                .into_any(),
                None => view! { <p class="pend-nota">"Elegido a mano: "<b>{m.nombre_completo()}</b>"."</p> }.into_any(),
            },
            _ => view! { <p class="pend-nota nuevo">"Elegí a qué miembro de la legión corresponde."</p> }.into_any(),
        };
        let difiere = m.as_ref().and_then(|m| {
            let decl = p.decl_grado.clone().filter(|g| !g.is_empty())?;
            (norm_rango(&decl) != norm_rango(m.grado())).then(|| {
                let g = if m.grado().is_empty() { "—".to_string() } else { m.grado().to_string() };
                view! { <p class="pend-nota aviso">"Declaró "<b>{decl}</b>" pero en la legión figura como "<b>{g}</b>". Se aprueba con el rango que elijas abajo."</p> }
            })
        });

        // Opciones de miembro
        let ocupados: HashMap<i64, String> = u.perfiles.with(|ps| ps.iter().filter(|x| x.id != p.id && aprobada(x)).filter_map(|x| Some((x.miembro_id?, x.nombre.clone()))).collect());
        let opcion = |x: &Miembro| {
            let otro = ocupados.get(&x.id).cloned();
            let txt = format!(
                "{} {}{}{}",
                x.grado(),
                x.nombre,
                if x.elite().is_empty() { String::new() } else { format!(" ({})", x.elite()) },
                otro.as_ref().map(|o| format!(" — ya es de {o}")).unwrap_or_default()
            );
            view! { <option value=x.id.to_string() selected=d.miembro == Sel::Id(x.id) disabled=otro.is_some()>{txt}</option> }
        };
        let legion = u.activos.with(|l| l.iter().map(opcion).collect_view());
        let tropas = u.tropas.with(|l| (!l.is_empty()).then(|| view! { <optgroup label="Tropas (pasa a la Legión al aprobar)">{l.iter().map(opcion).collect_view()}</optgroup> }));
        let clon = p.decl_clon.clone().filter(|c| !c.trim().is_empty());
        let hay_miembro = d.miembro != Sel::Ninguno;
        let puede = valido && hay_miembro && !d.grado.is_empty();

        let p_cambio = p.clone();
        let cambiar_m = cambiar.clone();
        let on_miembro = move |e: ev::Event| {
            let v = valor(&e);
            let sel = match v.as_str() {
                "nuevo" => Sel::Nuevo,
                "" => Sel::Ninguno,
                x => x.parse().map(Sel::Id).unwrap_or(Sel::Ninguno),
            };
            let m = match sel {
                Sel::Id(id) => u.candidato(id),
                _ => None,
            };
            let grado = grado_propuesto(&p_cambio, m.as_ref());
            let elite = m.as_ref().map(|m| m.elite().to_string()).unwrap_or_default();
            cambiar_m(Box::new(move |e| {
                e.miembro = sel;
                e.grado = grado;
                e.elite = elite;
            }));
        };
        let cambiar_g = cambiar.clone();
        let cambiar_e = cambiar.clone();
        let (p_rech, p_apr, d_apr, m_apr) = (p.clone(), p.clone(), d.clone(), m.clone());
        view! {
            {nota}{difiere}
            <div class="pend-campos">
                <label class="campo ancho-total"><span>"Nombre en la legión"</span>
                    <select class="entrada" data-campo="miembro" on:change=on_miembro>
                        <option value="" selected=d.miembro == Sel::Ninguno>"— Elegí su nombre en la legión —"</option>
                        {clon.map(|c| view! { <option value="nuevo" selected=d.miembro == Sel::Nuevo>{format!("➕ Agregar como miembro nuevo: {c}")}</option> })}
                        <optgroup label="Legión">{legion}</optgroup>
                        {tropas}
                    </select>
                </label>
                <label class="campo"><span>"Rango en la legión"</span>
                    <select class="entrada" data-campo="grado" disabled=!hay_miembro on:change=move |e| { let v = valor(&e); cambiar_g(Box::new(move |x| x.grado = v)); }>
                        <option value="" selected=d.grado.is_empty()>"—"</option>
                        {util::rangos_desc().map(|g| view! { <option value=g selected=g == d.grado>{g}</option> }).collect_view()}
                    </select>
                </label>
                <label class="campo"><span>"Élite"</span>
                    <select class="entrada" data-campo="elite" disabled=!hay_miembro on:change=move |e| { let v = valor(&e); cambiar_e(Box::new(move |x| x.elite = v)); }>
                        <option value="" selected=d.elite.is_empty()>"No"</option>
                        {config::ELITES.iter().map(|(k, t)| view! { <option value=*k selected=d.elite == *k>{*t}</option> }).collect_view()}
                    </select>
                </label>
            </div>
            <div class="pend-pie">
                {if valido {
                    view! { <div class="pend-permiso">"Entra como "<b>{permiso}</b>" "<small>"(automático)"</small></div> }.into_any()
                } else {
                    view! { <div class="pend-permiso invalido">"Solo élites o de SGT para arriba"</div> }.into_any()
                }}
                <div class="pend-acciones">
                    <button class="btn" data-accion="rechazar" on:click=move |_| {
                        let p = p_rech.clone();
                        cambiar_estado(
                            u,
                            p.id.clone(),
                            "rechazada",
                            Some((format!("¿Rechazar la cuenta de {} ({})? No va a poder entrar al panel. Después la podés volver a pendientes.", p.nombre, cuenta_txt(&p)), "Rechazar cuenta")),
                            format!("Cuenta de {} rechazada.", p.nombre),
                        );
                    }>"Rechazar"</button>
                    <button class="btn primario" data-accion="aprobar" disabled=move || !puede || ocupado.get()
                        on:click=move |_| aprobar(u, p_apr.clone(), d_apr.clone(), m_apr.clone(), ocupado)>"✓ Aprobar"</button>
                </div>
            </div>
        }
        .into_any()
    };
    view! {
        <article class="pend-card" data-pend=id.clone()>
            {identidad(&p, true)}
            <div class="pend-cuerpo">
                <section><h4>"Lo que declaró"</h4>{declarado(&p)}</section>
                <section><h4>"Aprobación"</h4>{aprobacion}</section>
            </div>
        </article>
    }
}

fn aprobar(u: U, p: Perfil, d: Eleccion, m: Option<Miembro>, ocupado: RwSignal<bool>) {
    let es_nuevo = d.miembro == Sel::Nuevo;
    if !es_nuevo && m.is_none() {
        return aviso_error("Elegí a qué miembro de la legión corresponde la cuenta.");
    }
    if d.grado.is_empty() {
        return aviso_error("Elegí el rango en la legión.");
    }
    let elite = if d.elite.is_empty() { m.as_ref().map(|m| m.elite().to_string()).unwrap_or_default() } else { d.elite.clone() };
    if !util::es_de_legion(&d.grado, &elite) {
        return aviso_error("Solo se aprueban cuentas de élites o de Sargento (SGT) para arriba.");
    }
    let permiso = nombre_rango(rango_web_de(&d.grado, &elite));
    let clon = p.decl_clon.clone().unwrap_or_default();
    let texto = match &m {
        None => format!("Se agrega a {} {clon} como miembro nuevo de la legión y {} va a poder entrar al panel como {permiso}.", d.grado, p.nombre),
        Some(m) => {
            let cambia = norm_rango(&d.grado) != norm_rango(m.grado());
            format!(
                "{} va a poder entrar al panel como {permiso}, vinculada a {} {}.{}{}",
                p.nombre,
                d.grado,
                m.nombre,
                if m.tropa { format!(" {} pasa de tropas a la Legión, con todo su historial.", m.nombre) } else { String::new() },
                if cambia { format!(" Su rango en la legión cambia de {} a {}.", if m.grado().is_empty() { "—" } else { m.grado() }, d.grado) } else { String::new() }
            )
        }
    };
    spawn_local(async move {
        if !confirmar("Aprobar cuenta", &texto, "Aprobar").await {
            return;
        }
        ocupado.try_set(true);
        let args = json!({
            "p_perfil": p.id,
            "p_miembro": m.as_ref().map(|m| m.id),
            "p_grado": d.grado,
            "p_elite": d.elite,
        });
        match rpc::<serde_json::Value>("aprobar_cuenta", args).await {
            Ok(_) => {
                u.elegidos.try_update_untracked(|e| {
                    e.remove(&p.id);
                });
                let quien = m.as_ref().map(|m| m.nombre.clone()).unwrap_or(clon);
                aviso(format!("Cuenta de {} aprobada y vinculada a {} {quien}.", p.nombre, d.grado));
                actualizar_pendientes();
                if let Err(e) = cargar_usuarios(u).await {
                    fallo(&e);
                }
            }
            Err(e) => fallo(&e),
        }
        ocupado.try_set(false);
    });
}

// ------------------------------------------------------------------ pestañas Completando datos y Rechazadas

fn fila_simple(p: &Perfil, detalle: AnyView, botones: AnyView) -> impl IntoView {
    view! {
        <div class="usr-fila">
            {identidad(p, false)}
            <div class="usr-fila-detalle">{detalle}</div>
            <div class="usr-fila-botones">{botones}</div>
        </div>
    }
}

#[component]
fn CompletandoDatos(u: U) -> impl IntoView {
    move || {
        let l: Vec<Perfil> = u.perfiles.with(|ps| ps.iter().filter(|p| p.estado == "datos").cloned().collect());
        if l.is_empty() {
            return view! {
                <div class="usr-vacio"><span>"✎"</span><strong>"Nadie está a mitad del registro"</strong>
                    <p>"Acá aparecen las cuentas que entraron con Discord pero todavía no mandaron sus datos de la legión."</p></div>
            }
            .into_any();
        }
        let filas = l
            .iter()
            .map(|p| {
                let (p1, id2) = (p.clone(), p.id.clone());
                let botones = view! {
                    <button class="btn chico" data-accion-sd="rechazar" on:click=move |_| {
                        let p = p1.clone();
                        cambiar_estado(
                            u,
                            p.id.clone(),
                            "rechazada",
                            Some((format!("¿Rechazar la cuenta de {} ({})? No va a poder entrar al panel.", p.nombre, cuenta_txt(&p)), "Rechazar cuenta")),
                            format!("Cuenta de {} rechazada.", p.nombre),
                        );
                    }>"Rechazar"</button>" "
                    <button class="btn chico peligro" on:click=move |_| borrar_cuenta(u, id2.clone())>"Borrar"</button>
                }
                .into_any();
                fila_simple(p, view! { <span class="tenue">"Todavía no mandó sus datos."</span> }.into_any(), botones)
            })
            .collect_view();
        view! {
            <p class="ayuda usr-intro">"Entraron con Discord pero todavía no mandaron sus datos (rango, nombre de clon, Jedi y Steam ID). Cuando los manden, pasan solas a Pendientes de aprobación."</p>
            {filas}
        }
        .into_any()
    }
}

#[component]
fn Rechazadas(u: U) -> impl IntoView {
    move || {
        let l: Vec<Perfil> = u.perfiles.with(|ps| ps.iter().filter(|p| p.estado == "rechazada").cloned().collect());
        if l.is_empty() {
            return view! {
                <div class="usr-vacio"><span>"✕"</span><strong>"No hay cuentas rechazadas"</strong>
                    <p>"Si rechazás una cuenta, queda acá: la podés volver a pendientes o borrar."</p></div>
            }
            .into_any();
        }
        let filas = l
            .iter()
            .map(|p| {
                let con_datos = p.decl_clon.as_deref().map(|c| !c.trim().is_empty()).unwrap_or(false);
                let detalle = if con_datos { declarado(p).into_any() } else { view! { <span class="tenue">"No llegó a mandar sus datos."</span> }.into_any() };
                let (id1, id2, nombre) = (p.id.clone(), p.id.clone(), p.nombre.clone());
                let botones = view! {
                    <button class="btn chico" on:click=move |_| {
                        let (estado, ok) = if con_datos {
                            ("pendiente", format!("{nombre} volvió a pendientes."))
                        } else {
                            ("datos", format!("{nombre} ya puede completar sus datos."))
                        };
                        cambiar_estado(u, id1.clone(), estado, None, ok);
                    }>{if con_datos { "Volver a pendientes" } else { "Dejar que complete sus datos" }}</button>" "
                    <button class="btn chico peligro" on:click=move |_| borrar_cuenta(u, id2.clone())>"Borrar"</button>
                }
                .into_any();
                fila_simple(p, detalle, botones)
            })
            .collect_view();
        view! {
            <p class="ayuda usr-intro">"Estas cuentas no pueden entrar al panel. Si fue un error, volvelas a pendientes para aprobarlas; si no, podés borrarlas."</p>
            {filas}
        }
        .into_any()
    }
}

// ================================================================== LOGS

const SECCIONES_LOG: [(&str, &str); 8] = [
    ("Actividades", "#c026d3"),
    ("Miembros", "#5b9cf5"),
    ("Calendario", "#3cc9a0"),
    ("Inactividades", "#a78bfa"),
    ("Cuentas", "#f5b942"),
    ("Anuncios", "#e5484d"),
    ("Reglamento", "#94a3b8"),
    ("Herramientas", "#f97316"),
];
const POR_PAGINA: usize = 300;

/// Valor entre comillas para los filtros lógicos de PostgREST.
fn comillas(v: &str) -> String {
    format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
}

async fn listar_logs(texto: &str, seccion: &str, despues_de: Option<(String, i64)>) -> Result<Vec<Log>, Error> {
    let mut q = de("logs").select("*").order("creado_en", false).order("id", false).limit(POR_PAGINA);
    if !seccion.is_empty() {
        q = q.eq("seccion", seccion);
    }
    let mut conds: Vec<String> = vec![];
    let t = texto.trim();
    if !t.is_empty() {
        let pat = comillas(&format!("*{}*", t.replace(['*', '%'], "")));
        conds.push(format!("or(quien.ilike.{pat},accion.ilike.{pat},detalle.ilike.{pat})"));
    }
    if let Some((ts, id)) = despues_de {
        let ts = comillas(&ts);
        conds.push(format!("or(creado_en.lt.{ts},and(creado_en.eq.{ts},id.lt.{id}))"));
    }
    if !conds.is_empty() {
        q = q.filtro("and", format!("({})", conds.join(",")));
    }
    q.get().await
}

#[component]
fn Logs() -> impl IntoView {
    let logs = RwSignal::new(Vec::<Log>::new());
    let hay_mas = RwSignal::new(false);
    let estado = RwSignal::new(0u8); // 0 cargando, 1 listo, 2 error
    let texto = RwSignal::new(String::new());
    let seccion = RwSignal::new(String::new());
    let pedido = StoredValue::new(0u32);
    let cargar = move |mas: bool| {
        let n = pedido.get_value() + 1;
        pedido.set_value(n);
        let despues = if mas { logs.with_untracked(|l| l.last().map(|x| (x.creado_en.clone(), x.id))) } else { None };
        if !mas {
            estado.set(0);
        }
        spawn_local(async move {
            let (t, s) = (texto.try_get_untracked().unwrap_or_default(), seccion.try_get_untracked().unwrap_or_default());
            let r = listar_logs(&t, &s, despues).await;
            // Si mientras tanto se pidió otra cosa (otro filtro), esta respuesta ya no sirve.
            if pedido.try_get_value() != Some(n) {
                return;
            }
            match r {
                Ok(nuevos) => {
                    hay_mas.set(nuevos.len() == POR_PAGINA);
                    if mas {
                        logs.update(|l| l.extend(nuevos));
                    } else {
                        logs.set(nuevos);
                    }
                    estado.set(1);
                }
                Err(e) => {
                    fallo(&e);
                    if !mas {
                        estado.set(2);
                    }
                }
            }
        });
    };
    cargar(false);
    // Búsqueda en vivo con una pausa corta (no una consulta por tecla).
    let espera = StoredValue::new(0u32);
    let buscar = move |v: String| {
        texto.set(v);
        let n = espera.get_value() + 1;
        espera.set_value(n);
        spawn_local(async move {
            gloo_timers::future::TimeoutFuture::new(350).await;
            if espera.try_get_value() == Some(n) {
                cargar(false);
            }
        });
    };
    let color = |s: &str| SECCIONES_LOG.iter().find(|x| x.0 == s).map(|x| x.1).unwrap_or("#8a92a1");
    view! {
        <section class="tarjeta logs-tarjeta">
            <header class="nom-cabecera"><span class="nom-icono" inner_html=config::svg_icono("logs", "")></span>
                <div><h2>"Logs del panel"</h2><p>"Quién hizo qué y cuándo: actividades, miembros, calendario, inactividades, cuentas, anuncios, reglamento y herramientas."</p></div>
            </header>
            <div class="herramientas">
                <input class="entrada" id="logs-buscar" placeholder="Buscar por persona, acción o detalle…" style="max-width:320px"
                    prop:value=move || texto.get() on:input=move |e| buscar(valor(&e))/>
                <select class="entrada" id="logs-seccion" style="max-width:200px" on:change=move |e| { seccion.set(valor(&e)); cargar(false); }>
                    <option value="">"Todas las secciones"</option>
                    {SECCIONES_LOG.iter().map(|(s, _)| view! { <option value=*s>{*s}</option> }).collect_view()}
                </select>
                <span class="espacio"></span>
                <button class="btn chico" id="logs-actualizar" on:click=move |_| cargar(false)>"↻ Actualizar"</button>
            </div>
            <div id="logs-lista">
                {move || match estado.get() {
                    0 => view! { <div class="vacio">"Cargando…"</div> }.into_any(),
                    2 => view! { <div class="vacio">"No se pudieron cargar los logs."</div> }.into_any(),
                    _ => {
                        let l = logs.get();
                        if l.is_empty() {
                            return view! { <div class="vacio">"No hay registros con ese filtro."</div> }.into_any();
                        }
                        let filas = l
                            .into_iter()
                            .map(|x| {
                                let iso = util::parse_ts(&x.creado_en).map(|t| t.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)).unwrap_or_default();
                                view! {
                                    <tr>
                                        <td class="mono logs-fecha" title=iso>{fecha_hora_corta(&x.creado_en)}</td>
                                        <td><strong>{x.quien.clone()}</strong></td>
                                        <td><span class="tag-act" style=format!("--c:{}", color(&x.seccion))>{x.seccion.clone()}</span></td>
                                        <td>{x.accion.clone()}</td>
                                        <td class="logs-detalle">{x.detalle.clone()}</td>
                                    </tr>
                                }
                            })
                            .collect_view();
                        view! {
                            <div class="envoltorio-tabla"><table class="datos tabla-logs">
                                <thead><tr><th>"Fecha"</th><th>"Quién"</th><th>"Sección"</th><th>"Acción"</th><th>"Detalle"</th></tr></thead>
                                <tbody>{filas}</tbody>
                            </table></div>
                        }
                        .into_any()
                    }
                }}
            </div>
            <div class="logs-pie"><button class="btn" id="logs-mas" hidden=move || !hay_mas.get() || estado.get() != 1 on:click=move |_| cargar(true)>"Cargar más"</button></div>
        </section>
    }
}

// ================================================================== HABILITACIÓN DE HERRAMIENTAS

#[component]
fn Habilitacion() -> impl IntoView {
    let a = app();
    let listo = RwSignal::new(false);
    spawn_local(async move {
        match crate::api::listar_bloqueadas().await {
            Ok(b) => app().bloqueadas.set(b),
            Err(e) => fallo(&e),
        }
        listo.try_set(true);
    });
    let rev = RwSignal::new(0u32);
    let ocupado = RwSignal::new(HashSet::<&'static str>::new());
    let cambiar = move |id: &'static str, bloquear: bool| {
        ocupado.update(|o| {
            o.insert(id);
        });
        let nom = config::seccion(id).map(|s| s.titulo).unwrap_or(id);
        spawn_local(async move {
            match crate::api::bloquear_herramienta(id, bloquear).await {
                Ok(()) => {
                    app().bloqueadas.update(|b| {
                        b.retain(|x| x != id);
                        if bloquear {
                            b.push(id.to_string());
                        }
                    });
                    aviso(if bloquear { format!("{nom} quedó bloqueada.") } else { format!("{nom} quedó habilitada.") });
                }
                Err(e) => {
                    fallo(&e);
                    rev.try_update(|r| *r += 1);
                }
            }
            ocupado.try_update(|o| {
                o.remove(id);
            });
        });
    };
    view! {
        <div class="tarjeta herr-tarjeta">
            <p class="tenue herr-ayuda">"Una herramienta bloqueada aparece en rojo con un candado y de Comandante para abajo no se puede usar. Los Mariscales y el Administrador Web la siguen pudiendo usar. Cada cambio queda en los Logs."</p>
            <Show when=move || listo.get() fallback=|| view! { <div class="vacio">"Cargando…"</div> }>
                <div class="herr-lista">
                    {config::HERRAMIENTAS_BLOQUEABLES
                        .iter()
                        .filter_map(|id| config::seccion(id))
                        .map(|s| {
                            let id = s.id;
                            let b = move || a.bloqueada(id);
                            view! {
                                <div class="herr-fila" class:bloq=b>
                                    <span class="herr-icono" inner_html=config::svg_icono(s.id, s.icono)></span>
                                    <div class="herr-txt">
                                        <b>{s.titulo}</b>{move || b().then(|| view! { <span inner_html=config::CANDADO></span> })}
                                        <small>{format!("{} · desde {}", s.grupo, nombre_rango(s.rango_minimo))}</small>
                                    </div>
                                    <span class="herr-estado">{move || if b() { "Bloqueada" } else { "Habilitada" }}</span>
                                    <label class="herr-switch" title=move || if b() { "Habilitar" } else { "Bloquear" }>
                                        <input type="checkbox" data-id=id
                                            prop:checked=move || { rev.track(); !b() }
                                            disabled=move || ocupado.with(|o| o.contains(id))
                                            on:change=move |e| cambiar(id, !tildado(&e))/>
                                        <span></span>
                                    </label>
                                </div>
                            }
                        })
                        .collect_view()}
                </div>
            </Show>
        </div>
    }
}

// ================================================================== ENLACES DE DISCORD (solo Administrador Web)

#[component]
fn Enlaces() -> impl IntoView {
    let listo = RwSignal::new(false);
    let ocupado = RwSignal::new(false);
    let campos = StoredValue::new(enlaces::CANALES.iter().map(|c| (c.0, c.1, RwSignal::new(String::new()))).collect::<Vec<_>>());
    let emoji = RwSignal::new(String::new());
    spawn_local(async move {
        match crate::api::obtener_ajustes().await {
            Ok(x) => {
                app().ajustes.set(x);
                let _ = campos.try_with_value(|cs| cs.iter().for_each(|(k, _, s)| s.set(enlaces::guardado(k))));
                emoji.try_set(enlaces::guardado(enlaces::EMOJI));
                listo.try_set(true);
            }
            Err(e) => fallo(&e),
        }
    });
    let guardar = move |e: ev::SubmitEvent| {
        e.prevent_default();
        if ocupado.get_untracked() {
            return;
        }
        let mut v = serde_json::Map::new();
        for (k, nombre, s) in campos.get_value() {
            let t = s.get_untracked().trim().trim_end_matches('/').to_string();
            if t.is_empty() {
                continue;
            }
            if !enlaces::es_canal(&t) {
                return aviso_error(format!("{nombre}: tiene que ser el enlace de un canal (https://discord.com/channels/servidor/canal)."));
            }
            v.insert(k.into(), t.into());
        }
        let em = emoji.get_untracked().trim().to_string();
        if !em.is_empty() {
            v.insert(enlaces::EMOJI.into(), em.into());
        }
        ocupado.set(true);
        spawn_local(async move {
            match enlaces::guardar(v).await {
                Ok(()) => aviso("Enlaces guardados."),
                Err(e) => fallo(&e),
            }
            ocupado.try_set(false);
        });
    };
    view! {
        <form class="tarjeta enl-tarjeta" on:submit=guardar>
            <p class="tenue herr-ayuda">"Canales a los que llevan los formatos. En Discord: clic derecho en el canal → "<strong>"Copiar enlace"</strong>". Si dejás uno vacío, ese botón no aparece. Los demás ven el cambio al recargar el panel."</p>
            <Show when=move || listo.get() fallback=|| view! { <div class="vacio">"Cargando…"</div> }>
                {enlaces::CANALES.iter().zip(campos.get_value()).map(|((k, nombre, ayuda), (_, _, s))| view! {
                    <label class="campo"><span>{*nombre}</span>
                        <input type="url" class="mono" name=*k maxlength="200" placeholder="https://discord.com/channels/…" autocomplete="off"
                            prop:value=move || s.get() on:input=move |e| s.set(valor(&e))/>
                        <small class="tenue">{*ayuda}</small></label>
                }).collect_view()}
                <label class="campo"><span>"Emoji del rol de PJ"</span>
                    <input class="mono" name="emoji" maxlength="80" placeholder="<:nombre:123456789012345678>" autocomplete="off"
                        prop:value=move || emoji.get() on:input=move |e| emoji.set(valor(&e))/>
                    <small class="tenue">"Va a los costados del título. Para uno del servidor, escribí "<code>"\\:nombre:"</code>" en Discord y copiá lo que aparece. Vacío = sin emoji."</small></label>
                <button class="btn primario" disabled=move || ocupado.get()>"Guardar enlaces"</button>
            </Show>
        </form>
    }
}
