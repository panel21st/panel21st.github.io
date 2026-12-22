//! Panel de control 21st — reescrito en Rust (Leptos → WebAssembly) sobre Supabase.

mod api;
mod config;
mod enlaces;
mod estado;
mod modelos;
mod sb;
mod shell;
mod ui;
mod util;
mod vistas;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(shell::Raiz);
    quitar_pantalla_de_carga();
}

/// Desvanece y quita la pantalla de carga de `index.html` una vez montado el panel.
fn quitar_pantalla_de_carga() {
    let Some(carga) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id("carga")) else { return };
    let _ = carga.class_list().add_1("fuera");
    gloo_timers::callback::Timeout::new(350, move || carga.remove()).forget();
}
