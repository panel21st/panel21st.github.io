//! Estructura de la app: arranque, acceso con Discord, pantalla de espera, menú lateral, barra superior y router.

use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api;
use crate::config::{self, nombre_rango, ICONO_DISCORD, NOMBRE_SITIO};
use crate::estado::{self, app, Pantalla, Ruta};
use crate::modelos::Perfil;
use crate::sb::{self, auth, realtime};
use crate::ui::{self, aviso, aviso_error, fallo, valor};
use crate::util;

// ------------------------------------------------------------------ raíz

#[component]
pub fn Raiz() -> impl IntoView {
    ui::crear_globales();
    let a = estado::crear();
    spawn_local(arrancar());

    // Router por hash: `#/seccion?param=…`
    let _h = window_event_listener(ev::hashchange, move |_| {
        let r = Ruta::desde_hash(&util::window().location().hash().unwrap_or_default());
        a.menu_abierto.set(false);
        if r != a.ruta.get_untracked() {
            a.ruta.set(r);
        } else {
            a.recargar();
        }
    });

    view! {
        {move || match a.pantalla.get() {
            Pantalla::Cargando => view! { <div class="vacio" style="padding-top:30vh">"Cargando…"</div> }.into_any(),
            Pantalla::SinConfig => view! { <SinConfig/> }.into_any(),
            Pantalla::Acceso => view! { <Acceso/> }.into_any(),
            Pantalla::Espera => view! { <Espera/> }.into_any(),
            Pantalla::App => view! { <Panel/> }.into_any(),
        }}
        <ui::Modales/>
        <ui::Avisos/>
    }
}

async fn arrancar() {
    let a = app();
    if let Err(e) = sb::cargar_config().await {
        leptos::logging::error!("{}", e.mensaje);
        a.pantalla.set(Pantalla::SinConfig);
        return;
    }
    if !sb::configurado() {
        a.pantalla.set(Pantalla::SinConfig);
        return;
    }
    if let Some(e) = auth::iniciar().await {
        aviso_error(e);
    }
    auth::mantener_viva();
    comprobar_sesion(false).await;
}

/// Lee la sesión y decide la pantalla (acceso, espera o panel).
pub async fn comprobar_sesion(con_aviso: bool) {
    let a = app();
    match api::sesion_actual().await {
        Ok(None) => a.pantalla.set(Pantalla::Acceso),
        Ok(Some(p)) => {
            realtime::conectar();
            if p.sin_discord() || !p.aprobada() {
                if con_aviso && p.estado == "pendiente" {
                    aviso("Tu cuenta todavía no fue aprobada.");
                }
                a.perfil.set(Some(p));
                a.pantalla.set(Pantalla::Espera);
            } else if a.pantalla.get_untracked() == Pantalla::App {
                // Ya está adentro: solo se actualiza lo que cambió (no se vuelve a montar el panel).
                let antes = a.perfil.get_untracked();
                if antes.as_ref() != Some(&p) {
                    let cambio_miembro = antes.as_ref().map(|x| x.miembro_id) != Some(p.miembro_id);
                    let id = p.miembro_id;
                    a.perfil.set(Some(p));
                    if cambio_miembro {
                        let m = match id {
                            Some(id) => api::obtener_miembro(id).await.unwrap_or(None),
                            None => None,
                        };
                        a.miembro.set(m);
                    }
                }
            } else {
                entrar_app(p).await;
            }
        }
        Err(e) => {
            fallo(&e);
            a.pantalla.set(Pantalla::Acceso);
        }
    }
}

async fn entrar_app(p: Perfil) {
    let a = app();
    a.corrigiendo_datos.set(false);
    let miembro_id = p.miembro_id;
    let rango = p.rango;
    a.perfil.set(Some(p));
    let (aj, bl, mi) = futures::join!(api::obtener_ajustes(), api::listar_bloqueadas(), async {
        match miembro_id {
            Some(id) => api::obtener_miembro(id).await,
            None => Ok(None),
        }
    });
    match aj {
        Ok(x) => a.ajustes.set(x),
        Err(e) => fallo(&e),
    }
    match bl {
        Ok(x) => a.bloqueadas.set(x),
        Err(e) => fallo(&e),
    }
    a.miembro.set(mi.unwrap_or(None));
    a.pantalla.set(Pantalla::App);
    thread_local! { static RELOJ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
    if !RELOJ.with(|r| r.replace(true)) {
        spawn_local(async {
            loop {
                util::sincronizar_reloj().await;
                gloo_timers::future::TimeoutFuture::new(10 * 60_000).await;
            }
        });
    }

    // Herramientas bloqueadas: todos los menús se actualizan solos.
    realtime::suscribir(&["herramientas_bloqueadas"], move |_| {
        spawn_local(async move {
            if let Ok(x) = api::listar_bloqueadas().await {
                app().bloqueadas.set(x);
            }
        })
    });
    // Cambios en mi propia cuenta (suspensión, rango, vínculo): se re-evalúa la sesión.
    let yo = a.mi_perfil_id();
    realtime::suscribir(&["perfiles"], move |c| {
        if c.nuevo.get("id").and_then(|v| v.as_str()) != Some(yo.as_str()) {
            return;
        }
        // Solo importa si cambió algo que afecta el acceso (no, p. ej., `notif_vistas_en` al abrir la campanita).
        const CAMPOS: [&str; 7] = ["rango", "estado", "suspendida", "miembro_id", "discord_id", "nombre", "rango_manual"];
        let actual = app().perfil.get_untracked().and_then(|p| serde_json::to_value(p).ok());
        let cambio = match actual {
            Some(v) => CAMPOS.iter().any(|k| c.nuevo.get(*k) != v.get(*k)),
            None => true,
        };
        if cambio {
            spawn_local(comprobar_sesion(false));
        }
    });
    // Contador de cuentas pendientes (solo cuenta filas; el original bajaba todos los perfiles).
    if rango >= 7 {
        actualizar_pendientes();
        realtime::suscribir(&["perfiles"], move |_| actualizar_pendientes());
    }
}

pub fn actualizar_pendientes() {
    spawn_local(async {
        if let Ok(n) = api::contar_pendientes().await {
            app().pendientes.set(n);
        }
    });
}

/// Cierra la sesión y limpia TODO el estado (el original dejaba suscripciones y cachés vivos).
pub async fn salir(global: bool) {
    realtime::desconectar();
    let r = auth::salir(global).await;
    let a = app();
    // Primero se cambia de pantalla (así el panel no se redibuja sin perfil) y se restaura el título.
    a.pantalla.set(Pantalla::Acceso);
    util::window().document().unwrap().set_title(NOMBRE_SITIO);
    a.perfil.set(None);
    a.miembro.set(None);
    a.ids_bu.set(None);
    a.bloqueadas.set(vec![]);
    a.pendientes.set(0);
    a.corrigiendo_datos.set(false);
    ui::cerrar_todos();
    let _ = util::window().location().set_hash("");
    a.pantalla.set(Pantalla::Acceso);
    if let Err(e) = r {
        if global {
            fallo(&e);
        }
    }
}

// ------------------------------------------------------------------ pantallas sin sesión

#[component]
fn SinConfig() -> impl IntoView {
    view! {
        <section class="acceso">
            <div class="acceso-tarjeta">
                <Marca grande=true/>
                <p class="acceso-sub">"Falta conectar el panel con Supabase."</p>
                <p class="ayuda-campo">"Completá "<span class="mono">"config.json"</span>" (junto a index.html) con la URL del proyecto y la clave "<b>"anon public"</b>" (Supabase › Project Settings › API) y recargá la página."</p>
            </div>
        </section>
    }
}

#[component]
fn Marca(#[prop(optional)] grande: bool) -> impl IntoView {
    view! {
        <div class="marca" class:grande=grande>
            <img class="marca-logo" src="img/logo-21.png" alt="Logo de la 21st"/>
            <span class="marca-texto">{NOMBRE_SITIO}</span>
        </div>
    }
}

#[component]
fn BotonDiscord(#[prop(into)] texto: String) -> impl IntoView {
    let ocupado = RwSignal::new(false);
    view! {
        <button type="button" class="btn btn-discord ancho btn-entrar-discord" disabled=move || ocupado.get()
            on:click=move |_| { ocupado.set(true); auth::entrar_con_discord(); }>
            <span inner_html=ICONO_DISCORD></span>{texto}
        </button>
    }
}

#[component]
fn Acceso() -> impl IntoView {
    let registrar = RwSignal::new(false);
    view! {
        <section class="acceso">
            <div class="acceso-tarjeta">
                <Marca grande=true/>
                <p class="acceso-sub">"Panel de gestión y registros de la legión"</p>
                <div class="pestanas pestanas-discord">
                    <button class="pestana" class:activa=move || !registrar.get() on:click=move |_| registrar.set(false)>"Iniciar sesión"</button>
                    <button class="pestana" class:activa=move || registrar.get() on:click=move |_| registrar.set(true)>"Registrarse"</button>
                </div>
                <Show when=move || !registrar.get()>
                    <div class="acceso-discord">
                        <BotonDiscord texto="Entrar con Discord"/>
                        <p class="ayuda-campo">"¿Todavía no tenés cuenta? Tocá "<b>"Registrarse"</b>" arriba."</p>
                    </div>
                </Show>
                <Show when=move || registrar.get()>
                    <div class="acceso-discord">
                        <ol class="pasos-registro">
                            <li><b>"Vinculá tu Discord."</b>" Te lleva a Discord para autorizar y volvés acá solo."</li>
                            <li><b>"Completá tus datos de la legión:"</b>" rango, nombre de clon, nombre Jedi y Steam ID."</li>
                            <li><b>"Esperá la aprobación."</b>" Un administrador confirma quién sos y te habilita el panel."</li>
                        </ol>
                        <BotonDiscord texto="Registrarme con Discord"/>
                    </div>
                </Show>
            </div>
        </section>
    }
}

/// Chip con la cuenta de Discord verificada.
#[component]
pub fn ChipDiscord(perfil: Perfil, #[prop(optional)] con_id: bool) -> impl IntoView {
    if perfil.sin_discord() {
        return view! { <span class="tenue">"Sin Discord vinculado"</span> }.into_any();
    }
    let id = perfil.discord_id.clone().unwrap_or_default();
    let usuario = perfil.discord_usuario.clone().unwrap_or_default();
    let nombre = perfil.discord_nombre.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| usuario.clone());
    view! {
        <span class="chip-discord" title=format!("Discord ID {id}")>
            {perfil.avatar_seguro().map(|u| view! { <img src=u alt=""/> })}
            <span>
                <strong>{nombre}</strong>
                <small>{format!("@{usuario}")}{con_id.then(|| view! { " · "<span class="mono">{id.clone()}</span> })}</small>
            </span>
            <b class="chip-discord-ok">"✓ Verificado"</b>
        </span>
    }
    .into_any()
}

#[component]
fn Espera() -> impl IntoView {
    let a = app();
    let p = move || a.perfil.get().unwrap_or_default();

    // Si está pendiente, la pantalla pasa sola al panel cuando la aprueban.
    realtime::suscribir_vista(&["perfiles"], move || spawn_local(comprobar_sesion(false)));

    let baja = move || p().de_baja();
    let rechazada = move || p().estado == "rechazada";
    let discord = move || !baja() && !rechazada() && p().sin_discord();
    let datos = move || !baja() && !rechazada() && !discord() && (p().estado == "datos" || a.corrigiendo_datos.get());

    let (icono, titulo, texto) = (
        move || if discord() { "🔗" } else if baja() || rechazada() { "✕" } else if datos() { "✎" } else { "⏳" },
        move || {
            if baja() {
                "Tu cuenta está suspendida"
            } else if rechazada() {
                "Cuenta no aprobada"
            } else if discord() {
                "Vinculá tu Discord"
            } else if datos() {
                "Completá tus datos de la legión"
            } else {
                "Cuenta pendiente de aprobación"
            }
        },
        move || {
            if discord() {
                "Para pedir acceso al panel, primero vinculá tu cuenta de Discord: así un administrador puede confirmar quién sos."
            } else if baja() {
                "El Administrador Web suspendió tu cuenta, así que por ahora no podés entrar al panel. Si creés que es un error, hablá con el Administrador Web."
            } else if rechazada() {
                "Un administrador no aprobó esta cuenta. Si creés que es un error, hablá con un administrador de la legión."
            } else if datos() {
                "Antes de pedir acceso al panel, declará tus datos in-game. Con esto un administrador te identifica y aprueba tu cuenta."
            } else {
                "Tus datos se enviaron. Un administrador tiene que aprobar tu cuenta y vincularla con tu nombre en la legión antes de que puedas entrar al panel. Esta pantalla se actualiza sola cuando te aprueben."
            }
        },
    );
    let cuenta = move || {
        let p = p();
        match p.discord_usuario.clone().filter(|s| !s.is_empty()) {
            Some(u) => format!("{} · @{u}", p.nombre),
            None => p.nombre.clone(),
        }
    };
    let vinculando = RwSignal::new(false);
    let vincular = move |_| {
        vinculando.set(true);
        spawn_local(async move {
            if let Err(e) = auth::vincular_discord().await {
                fallo(&e);
                vinculando.set(false);
            }
        });
    };
    let mostrar_resumen = move || !datos() && !discord() && !rechazada() && p().decl_clon.as_deref().map(|s| !s.is_empty()).unwrap_or(false);

    view! {
        <section class="acceso">
            <div class="acceso-tarjeta espera-tarjeta">
                <Marca grande=true/>
                <div class="espera-icono">{icono}</div>
                <h2>{titulo}</h2>
                <p class="acceso-sub">{texto}</p>
                <p class="espera-cuenta">{cuenta}</p>
                <Show when=discord>
                    <div class="espera-discord">
                        <button type="button" class="btn btn-discord ancho" disabled=move || vinculando.get() on:click=vincular>
                            <span inner_html=ICONO_DISCORD></span>"Vincular mi Discord"
                        </button>
                        <p class="ayuda-campo">"Te lleva a Discord para autorizar y volvés acá solo."</p>
                    </div>
                </Show>
                <Show when=datos>
                    <FormDatos/>
                </Show>
                <Show when=mostrar_resumen>
                    {move || {
                        let p = p();
                        view! {
                            <div class="decl-resumen">
                                <div><span class="dato-etiqueta">"Rango"</span><div>{p.decl_grado.clone().unwrap_or_default()}</div></div>
                                <div><span class="dato-etiqueta">"Clon"</span><div>{p.decl_clon.clone().unwrap_or_default()}</div></div>
                                <div><span class="dato-etiqueta">"Jedi"</span><div>{p.decl_jedi.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| "—".into())}</div></div>
                                <div><span class="dato-etiqueta">"Steam ID"</span><div class="mono">{p.decl_steam.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| "—".into())}</div></div>
                                <div><span class="dato-etiqueta">"Discord"</span><div><ChipDiscord perfil=p.clone()/></div></div>
                            </div>
                        }
                    }}
                </Show>
                <div class="espera-botones">
                    <Show when=move || p().estado == "pendiente" && !datos() && !discord()>
                        <button class="btn" on:click=move |_| a.corrigiendo_datos.set(true)>"Corregir mis datos"</button>
                    </Show>
                    <Show when=move || !datos() && !discord()>
                        <button class="btn primario" on:click=move |_| spawn_local(comprobar_sesion(true))>"Comprobar de nuevo"</button>
                    </Show>
                    <button class="btn" on:click=move |_| spawn_local(salir(false))>"Cerrar sesión"</button>
                </div>
            </div>
        </section>
    }
}

#[component]
fn FormDatos() -> impl IntoView {
    let a = app();
    let p = a.perfil.get_untracked().unwrap_or_default();
    let grado = RwSignal::new(p.decl_grado.clone().unwrap_or_default());
    let clon = RwSignal::new(p.decl_clon.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| p.nombre.clone()));
    let jedi = RwSignal::new(p.decl_jedi.clone().unwrap_or_default());
    let steam = RwSignal::new(p.decl_steam.clone().unwrap_or_default());
    let error = RwSignal::new(String::new());
    let enviando = RwSignal::new(false);

    let enviar = move |e: ev::SubmitEvent| {
        e.prevent_default();
        let st = steam.get_untracked().trim().to_uppercase();
        if util::steam_a64(&st).is_none() {
            error.set("El Steam ID no es válido. Poné el STEAM_0:X:XXXXX o el SteamID64 (7656119…).".into());
            return;
        }
        error.set(String::new());
        enviando.set(true);
        spawn_local(async move {
            match api::completar_datos_cuenta(&grado.get_untracked(), clon.get_untracked().trim(), jedi.get_untracked().trim(), &st).await {
                Ok(()) => {
                    app().corrigiendo_datos.set(false);
                    aviso("Datos enviados. Ahora falta que un administrador apruebe tu cuenta.");
                    comprobar_sesion(false).await;
                }
                Err(e) => error.set(e.mensaje),
            }
            enviando.try_set(false);
        });
    };

    view! {
        <form class="form-datos" on:submit=enviar>
            <label class="campo"><span>"Rango in-game *"</span>
                <select required prop:value=move || grado.get() on:change=move |e| grado.set(valor(&e))>
                    <option value="">"— Elegí tu rango —"</option>
                    {util::rangos_desc().map(|r| view! { <option value=r selected=grado.get_untracked() == r>{r}</option> }).collect_view()}
                </select>
            </label>
            <label class="campo"><span>"Nombre de clon *"</span>
                <input required minlength="2" maxlength="60" placeholder="Como figura in-game" prop:value=move || clon.get() on:input=move |e| clon.set(valor(&e))/>
            </label>
            <label class="campo"><span>"Nombre Jedi"</span>
                <input maxlength="60" placeholder="Dejalo vacío si no tenés" prop:value=move || jedi.get() on:input=move |e| jedi.set(valor(&e))/>
            </label>
            <label class="campo"><span>"Steam ID *"</span>
                <input class="mono" required maxlength="40" placeholder="STEAM_0:0:123456 o 7656119…" prop:value=move || steam.get() on:input=move |e| steam.set(valor(&e))/>
            </label>
            <p class="ayuda-campo" style="margin:-8px 0 12px">
                "Lo ves en el juego escribiendo "<span class="mono">"status"</span>" en la consola, o en "
                <a href="https://steamid.io" target="_blank" rel="noopener noreferrer">"steamid.io"</a>" pegando el link de tu perfil de Steam."
            </p>
            <div class="campo"><span>"Discord"</span><div id="datos-discord"><ChipDiscord perfil=p.clone()/></div></div>
            <Show when=move || !error.get().is_empty()><p class="error">{move || error.get()}</p></Show>
            <button class="btn primario ancho" disabled=move || enviando.get()>"Enviar mis datos"</button>
        </form>
    }
}

// ------------------------------------------------------------------ panel

#[component]
fn Panel() -> impl IntoView {
    let a = app();
    view! {
        <div id="app" class="app" class:menu-abierto=move || a.menu_abierto.get()>
            <aside class="lateral" id="lateral">
                <Marca/>
                <Menu/>
                <div class="lateral-pie">
                    <div class="usuario">
                        <Avatar/>
                        <div class="usuario-datos">
                            <div class="usuario-nombre">{move || a.perfil.with(|p| p.as_ref().map(|p| p.nombre.clone()).unwrap_or_default())}</div>
                            <div class="usuario-rango">{move || {
                                let r = nombre_rango(a.mi_rango());
                                match a.miembro.get() { Some(m) => format!("{r} · {}", m.nombre_completo()), None => r }
                            }}</div>
                        </div>
                        <button class="btn-salir" title="Cerrar sesión" aria-label="Cerrar sesión" on:click=move |_| spawn_local(salir(false))>
                            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M15 4h3a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-3"/><path d="M10 16l-4-4 4-4M6 12h10"/></svg>
                        </button>
                    </div>
                </div>
            </aside>
            <div class="cortina" on:click=move |_| a.menu_abierto.set(false)></div>
            <main class="principal">
                <BarraSuperior/>
                <div id="contenido" class="contenido"><Contenido/></div>
            </main>
        </div>
    }
}

#[component]
fn Avatar() -> impl IntoView {
    let a = app();
    let ids = RwSignal::new(None::<std::sync::Arc<std::collections::HashSet<i64>>>);
    spawn_local(async move {
        let s = estado::ids_bu().await;
        ids.try_set(Some(s));
    });
    move || {
        let inicial = a.perfil.with(|p| p.as_ref().and_then(|p| p.nombre.chars().next()).map(|c| c.to_uppercase().to_string()).unwrap_or_default());
        match (a.miembro.get(), ids.get()) {
            (Some(m), Some(ids)) => {
                let r = ui::retrato::retrato_de(&m, &ids);
                view! { <div class="avatar con-retrato" class:iconico=r.clave == "iconico"><img src=r.src alt=""/></div> }.into_any()
            }
            _ => view! { <div class="avatar">{inicial}</div> }.into_any(),
        }
    }
}

#[component]
fn Menu() -> impl IntoView {
    let a = app();
    let activo = move || {
        let id = a.ruta.with(|r| r.id.clone());
        config::seccion(&id).map(|s| s.padre.unwrap_or(s.id).to_string()).unwrap_or(id)
    };
    view! {
        <nav id="menu" class="menu">
            {move || {
                let mut grupo = "";
                let mut out: Vec<AnyView> = vec![];
                let rango = a.mi_rango();
                for s in a.secciones_visibles().into_iter().filter(|s| s.en_menu) {
                    if s.grupo != grupo {
                        grupo = s.grupo;
                        out.push(view! { <div class="menu-grupo">{s.grupo}</div> }.into_any());
                    }
                    let bloqueada = a.bloqueada(s.id);
                    let habilitada = config::SECCIONES_HABILITADAS.contains(&s.id);
                    let title = if bloqueada {
                        if rango >= 7 { "Bloqueada: solo la pueden usar Mariscales y el Administrador Web" } else { "Herramienta bloqueada" }
                    } else if habilitada { "Ya se puede usar" } else { "" };
                    let id = s.id;
                    let es_admin_item = id == "admin";
                    out.push(view! {
                        <a class="menu-item" class:habilitada=habilitada class:bloqueada=bloqueada class:activo=move || activo() == id
                            href=format!("#/{id}") title=title>
                            <span class="menu-icono" inner_html=config::svg_icono(id, s.icono)></span>
                            {s.titulo}
                            {bloqueada.then(|| view! { <span inner_html=config::CANDADO></span> })}
                            {es_admin_item.then(|| view! {
                                <Show when=move || { a.pendientes.get() > 0 }>
                                    <span class="menu-contador" title=move || {
                                        let n = a.pendientes.get();
                                        format!("{n} {} de aprobación", if n == 1 { "cuenta pendiente" } else { "cuentas pendientes" })
                                    }>{move || a.pendientes.get()}</span>
                                </Show>
                            })}
                        </a>
                    }.into_any());
                }
                out
            }}
        </nav>
    }
}

#[component]
fn BarraSuperior() -> impl IntoView {
    let a = app();
    let reloj = RwSignal::new(util::hora_reloj());
    spawn_local(async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(1000).await;
            if reloj.try_set(util::hora_reloj()).is_some() {
                break; // la barra ya no existe
            }
        }
    });
    let ordenable = move || {
        let id = a.ruta.with(|r| r.id.clone());
        a.es_admin() && config::SECCIONES_ORDENABLES.contains(&id.as_str()) && !a.sin_permiso_bloqueada(&id)
    };
    let alternar_orden = move |_| {
        let nuevo = !a.ordenando.get_untracked();
        a.ordenando.set(nuevo);
        util::storage_set("bd21_ordenando", if nuevo { "1" } else { "0" });
        aviso(if nuevo { "Modo orden activado: arrastrá los nombres (solo dentro del mismo rango)." } else { "Modo orden desactivado." });
        a.recargar();
    };
    // `body.ordenando` según el modo y la sección.
    Effect::new(move |_| {
        let si = ordenable() && a.ordenando.get();
        if let Some(b) = util::window().document().and_then(|d| d.body()) {
            let _ = b.class_list().toggle_with_force("ordenando", si);
        }
    });
    view! {
        <header class="barra-superior">
            <button class="btn-icono solo-movil" aria-label="Abrir menú" aria-expanded=move || a.menu_abierto.get().to_string()
                on:click=move |_| a.menu_abierto.update(|m| *m = !*m)>"☰"</button>
            <h1 id="titulo-seccion">{move || titulo_actual()}</h1>
            <Show when=ordenable>
                <button class="chip chip-ordenar" class:activo=move || a.ordenando.get()
                    title="Modo orden: arrastrá los nombres para cambiar el orden dentro de cada rango" on:click=alternar_orden>
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 6h13M8 12h13M8 18h13"/><path d="M3 9l1.5-3L6 9M3 15l1.5 3L6 15"/></svg>
                    <span>"Ordenar"</span>
                </button>
            </Show>
            <crate::vistas::notificaciones::Campana/>
            <span class="chip reloj" title="Hora de España peninsular (sincronizada con el servidor)">
                <span class="reloj-hora">{move || reloj.get()}</span><span class="reloj-zona">"ESP"</span>
            </span>
        </header>
    }
}

/// Sección que corresponde a la ruta (o la primera visible si no existe o no tiene permiso).
fn seccion_actual() -> Option<&'static config::Seccion> {
    let a = app();
    let id = a.ruta.with(|r| r.id.clone());
    let vis = a.secciones_visibles();
    vis.iter().find(|s| s.id == id).copied().or_else(|| vis.first().copied())
}

fn titulo_actual() -> String {
    match seccion_actual() {
        Some(s) => s.titulo.to_string(),
        None => "Sin acceso".into(),
    }
}

#[component]
fn Contenido() -> impl IntoView {
    let a = app();
    // Solo se vuelve a dibujar si cambia la ruta, se pide recargar o cambia el permiso sobre la sección actual.
    let clave = Memo::new(move |_| {
        let sec = seccion_actual().map(|s| s.id);
        let bloqueo = sec.map(|s| a.sin_permiso_bloqueada(s)).unwrap_or(false);
        (a.ruta.get(), a.version.get(), sec, bloqueo, a.mi_rango())
    });
    Effect::new(move |_| {
        let t = titulo_actual();
        clave.track();
        util::window().document().unwrap().set_title(&format!("{t} · {NOMBRE_SITIO}"));
        util::window().scroll_to_with_x_and_y(0.0, 0.0);
    });
    move || {
        let (ruta, _, sec, bloqueo, _) = clave.get();
        let Some(id) = sec else {
            let r = nombre_rango(a.mi_rango());
            return view! {
                <div class="vista"><div class="sin-acceso tarjeta">
                    <h2>"Sin acceso al panel"</h2>
                    <p>{format!("El panel de control es para élites y para sargentos en adelante. Tu cuenta ({r}) todavía no tiene acceso.")}</p>
                    <p class="tenue">"Si ascendiste o te asignaron una élite, pedile a un administrador que actualice tu cuenta. Para salir, usá el botón de abajo a la izquierda."</p>
                </div></div>
            }
            .into_any();
        };
        if bloqueo {
            let t = config::seccion(id).map(|s| s.titulo).unwrap_or("");
            return view! {
                <div class="vista"><div class="sin-acceso tarjeta herr-bloqueada">
                    <svg viewBox="0 0 24 24" width="40" height="40" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/></svg>
                    <h2>"Herramienta bloqueada"</h2>
                    <p>{format!("{t} todavía no está habilitada para su uso.")}</p>
                    <p class="tenue">"Cuando la Comandancia la habilite, vas a poder entrar desde el menú."</p>
                </div></div>
            }
            .into_any();
        }
        view! { <div class="vista">{crate::vistas::vista(id, ruta)}</div> }.into_any()
    }
}

/// Para formularios: deshabilita y muestra errores de una acción async.
pub fn con_ocupado<F>(ocupado: RwSignal<bool>, f: F)
where
    F: std::future::Future<Output = Result<(), sb::Error>> + 'static,
{
    ocupado.set(true);
    spawn_local(async move {
        if let Err(e) = f.await {
            fallo(&e);
        }
        ocupado.try_set(false);
    });
}
