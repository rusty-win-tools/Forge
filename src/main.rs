#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod compare;
mod dashboard;
mod history;
mod import;
mod timing;

#[cfg(test)]
mod tests;

fn main() {
    pulse_ui::run("Forge", dashboard::Dashboard::new);
}
