//! Selector de fecha propio (reemplaza el calendario del navegador). Valor `AAAA-MM-DD` en una señal.

use chrono::{Datelike, Duration, NaiveDate};
use leptos::ev;
use leptos::prelude::*;

use crate::util::{fecha_larga, hoy, iso, nombre_mes, parse_fecha, DIAS};

/// `valor`: fecha elegida (`""` = ninguna). `min`/`max`: límites opcionales en `AAAA-MM-DD`.
#[component]
pub fn SelectorFecha(
    valor: RwSignal<String>,
    #[prop(optional, into)] min: Signal<Option<String>>,
    #[prop(optional, into)] max: Signal<Option<String>>,
) -> impl IntoView {
    let abierto = RwSignal::new(false);
    // Primer día del mes que se está mirando.
    let vista = RwSignal::new(NaiveDate::from_ymd_opt(2000, 1, 1).unwrap());
    let caja = NodeRef::<leptos::html::Div>::new();

    let abrir = move |si: bool| {
        if si {
            let base = parse_fecha(&valor.get_untracked())
                .or_else(|| max.get_untracked().and_then(|m| parse_fecha(&m)))
                .unwrap_or_else(hoy);
            vista.set(base.with_day(1).unwrap());
        }
        abierto.set(si);
    };

    // Cerrar con clic afuera.
    let h = window_event_listener(ev::pointerdown, move |e| {
        if !abierto.get_untracked() {
            return;
        }
        use wasm_bindgen::JsCast;
        let dentro = caja
            .get_untracked()
            .zip(e.target().and_then(|t| t.dyn_into::<web_sys::Node>().ok()))
            .map(|(c, t)| c.contains(Some(&t)))
            .unwrap_or(false);
        if !dentro {
            abierto.set(false);
        }
    });

    on_cleanup(move || h.remove());

    let texto = move || parse_fecha(&valor.get()).map(fecha_larga).unwrap_or_else(|| "Elegir fecha".into());
    let mes_iso = |d: NaiveDate| iso(d)[..7].to_string();

    let dias = move || {
        let v = vista.get();
        let (a, m) = (v.year(), v.month());
        let hueco = v.weekday().num_days_from_monday() as usize;
        let ult = if m == 12 { NaiveDate::from_ymd_opt(a + 1, 1, 1) } else { NaiveDate::from_ymd_opt(a, m + 1, 1) }.unwrap() - Duration::days(1);
        let (mn, mx, sel, h) = (min.get(), max.get(), valor.get(), iso(hoy()));
        let mut celdas: Vec<AnyView> = (0..hueco).map(|_| view! { <span></span> }.into_any()).collect();
        for d in 1..=ult.day() {
            let f = iso(NaiveDate::from_ymd_opt(a, m, d).unwrap());
            let fuera = mn.as_ref().map(|x| f < *x).unwrap_or(false) || mx.as_ref().map(|x| f > *x).unwrap_or(false);
            let clase = format!("{} {}", if f == sel { "elegido" } else { "" }, if f == h { "hoy" } else { "" });
            let f2 = f.clone();
            celdas.push(
                view! {
                    <button type="button" class=clase disabled=fuera on:click=move |_| { valor.set(f2.clone()); abierto.set(false); }>{d}</button>
                }
                .into_any(),
            );
        }
        celdas
    };
    let puede_ant = move || {
        let v = vista.get();
        min.get().map(|mn| mes_iso(v - Duration::days(1)) >= mn[..7].to_string()).unwrap_or(true)
    };
    let puede_sig = move || {
        let v = vista.get();
        max.get().map(|mx| mes_iso(v + Duration::days(32)) <= mx[..7].to_string()).unwrap_or(true)
    };
    let mover = move |delta: i32| {
        let v = vista.get_untracked();
        let (a, m) = crate::util::mover_mes(v.year(), v.month(), delta);
        vista.set(NaiveDate::from_ymd_opt(a, m, 1).unwrap());
    };

    view! {
        <div class="sel-fecha" node_ref=caja on:keydown=move |e| if e.key() == "Escape" && abierto.get_untracked() { e.stop_propagation(); abierto.set(false); }>
            <button type="button" class="sel-fecha-btn" aria-haspopup="dialog" aria-expanded=move || abierto.get().to_string()
                on:click=move |_| abrir(!abierto.get_untracked())>
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><rect x="3.5" y="5" width="17" height="15" rx="2.5"/><path d="M3.5 10h17M8 3v4M16 3v4"/></svg>
                <span class="sel-fecha-txt">{texto}</span><i aria-hidden="true">"▾"</i>
            </button>
            <Show when=move || abierto.get()>
                <div class="sel-fecha-pop" role="dialog" aria-label="Elegir fecha">
                    <div class="sel-fecha-cab">
                        <button type="button" aria-label="Mes anterior" disabled=move || !puede_ant() on:click=move |_| mover(-1)>"‹"</button>
                        <strong>{move || format!("{} {}", nombre_mes(vista.get().month()), vista.get().year())}</strong>
                        <button type="button" aria-label="Mes siguiente" disabled=move || !puede_sig() on:click=move |_| mover(1)>"›"</button>
                    </div>
                    <div class="sel-fecha-sem">{DIAS.iter().map(|d| view! { <span>{d.chars().take(2).collect::<String>()}</span> }).collect_view()}</div>
                    <div class="sel-fecha-dias">{dias}</div>
                </div>
            </Show>
        </div>
    }
}
