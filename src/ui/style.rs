use gtk4::gdk;

const CSS: &str = r#"
window.dictator-panel,
window.dictator-history {
    background-color: transparent;
    background-image: none;
}

.panel-root,
.history-root {
    background-color: #181825;
    background-image: none;
    border: 1px solid #45475a;
    border-radius: 18px;
    box-shadow: none;
    color: #cdd6f4;
}

.panel-root {
    padding: 15px;
}

.panel-root.capsule {
    padding: 7px;
    border-radius: 999px;
}

.history-root {
    padding: 13px;
}

button {
    min-height: 34px;
    padding: 5px 10px;
    border: 1px solid transparent;
    border-radius: 9px;
    background-color: #313244;
    background-image: none;
    box-shadow: none;
    color: #cdd6f4;
}

button:hover {
    background-color: #585b70;
    background-image: none;
    box-shadow: none;
}

button:active,
button:checked {
    background-color: #45475a;
    background-image: none;
    box-shadow: none;
}

button:disabled {
    opacity: 0.5;
    background-image: none;
    box-shadow: none;
}

button label {
    color: inherit;
}

button.flat {
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    color: #a6adc8;
}

button.flat:hover {
    background-color: #313244;
}

button.danger {
    color: #f38ba8;
}

button.primary,
button.stop {
    background-color: #a6e3a1;
    background-image: none;
    box-shadow: none;
    color: #11111b;
    font-weight: 650;
}

button.primary label,
button.stop label {
    color: #11111b;
}

button.primary:hover,
button.stop:hover {
    background-color: #b8efb4;
}

button.primary:active,
button.stop:active {
    background-color: #94d190;
}

button.icon-button {
    min-width: 32px;
    min-height: 32px;
    padding: 0;
    border-radius: 999px;
}

button.icon-button.stop {
    min-width: 36px;
    min-height: 36px;
}

.panel-title {
    font-size: 15px;
    font-weight: 650;
}

.target {
    font-size: 12px;
    color: #a6adc8;
    margin-top: 2px;
    margin-bottom: 12px;
}

.notice {
    color: #fab387;
    font-size: 13px;
    margin-top: 9px;
    margin-bottom: 9px;
}

.feedback {
    color: #a6adc8;
    font-size: 12px;
    margin-top: 8px;
}

.timer {
    color: #a6adc8;
    font-size: 12px;
    font-weight: 570;
}

.live-dot {
    min-width: 6px;
    min-height: 6px;
    background-color: #a6e3a1;
    background-image: none;
    border-radius: 999px;
}

.processing-label {
    font-size: 13px;
    font-weight: 560;
}

.transcript {
    background-color: #313244;
    background-image: none;
    border: 1px solid #45475a;
    border-radius: 9px;
    color: #cdd6f4;
}

window.dictator-panel textview,
window.dictator-history textview,
window.dictator-panel textview text,
window.dictator-history textview text {
    background-color: #313244;
    background-image: none;
    color: #cdd6f4;
}

window.dictator-panel scrolledwindow.transcript viewport,
window.dictator-history scrolledwindow.transcript viewport {
    background-color: #313244;
    background-image: none;
}

textview text selection {
    background-color: #a6e3a1;
    color: #11111b;
}

.history-title {
    font-size: 14px;
    font-weight: 640;
}

.detail-title {
    font-size: 15px;
    font-weight: 650;
}

.detail-date {
    color: #a6adc8;
    font-size: 11px;
}

scrolledwindow.history-list,
scrolledwindow.history-list viewport {
    background-color: #181825;
    background-image: none;
}

list {
    background-color: #181825;
    background-image: none;
}

list row {
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    padding: 0;
    margin-bottom: 3px;
    border-radius: 9px;
}

list row:hover {
    background-color: #313244;
}

list row.entry-row:selected {
    background-color: #313244;
    border-left: 2px solid #a6e3a1;
}

.entry {
    padding: 6px;
}

.entry-title {
    color: #cdd6f4;
}

.entry-time {
    color: #a6adc8;
    font-size: 11px;
}

scrollbar {
    background-color: transparent;
    border: none;
}

scrollbar slider {
    background-color: #585b70;
    border-radius: 999px;
    min-width: 6px;
    min-height: 6px;
}

scrollbar slider:hover {
    background-color: #a6adc8;
}

scrolledwindow {
    background-color: transparent;
    border: none;
}

spinner {
    color: #a6e3a1;
}
"#;

pub fn install(display: &gdk::Display) {
    let provider = gtk4::CssProvider::new();
    provider.load_from_data(CSS);
    gtk4::style_context_add_provider_for_display(
        display,
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_USER + 1,
    );
}
