//! Live loopback control; MCP clients connect through the same transport.
use crate::VectorcraftApp;

pub(crate) struct Runtime {
    pub port: Option<u16>,
    #[cfg(not(target_arch = "wasm32"))]
    listener: Option<craft::automation::server::Listening>,
    requested_port: u16,
    error: String,
    ctx: Option<egui::Context>,
    pub generation: u64,
}
impl Default for Runtime {
    fn default() -> Self {
        Self {
            port: None,
            #[cfg(not(target_arch = "wasm32"))]
            listener: None,
            requested_port: 7979,
            error: String::new(),
            ctx: None,
            generation: 0,
        }
    }
}
impl VectorcraftApp {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn install_control(&mut self, endpoint: crate::ControlEndpoint) {
        self.channel = Some(craft::automation::ControlChannel::new(endpoint.requests));
        self.automation_rt.port = Some(endpoint.port);
        self.automation_rt.listener = Some(endpoint.listener);
        self.automation_rt.generation += 1;
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn start_control(&mut self, port: u16, ctx: egui::Context) -> Result<(), String> {
        if self.channel.is_some() || self.is_remote_session() {
            return Err("control endpoint is already enabled".into());
        }
        if port == 0 {
            return Err("Choose an explicit port from 1 to 65535".into());
        }
        let endpoint = self.services.control_start.as_mut().ok_or("control transport unavailable in this host")?(port, ctx)?;
        self.install_control(endpoint);
        Ok(())
    }
    #[cfg(target_arch = "wasm32")]
    pub fn start_control(&mut self, _: u16, _: egui::Context) -> Result<(), String> {
        Err("native control transport unavailable".into())
    }
    fn stop_control(&mut self) {
        self.channel = None;
        self.deferred_control = None;
        self.pointer_waits.clear();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.automation_rt.listener = None;
        }
        self.remote_input.reset();
        self.automation_rt.port = None;
        self.automation_rt.generation += 1;
    }
    fn control_available(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.services.control_start.is_some()
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }
}

pub(crate) fn command(app: &mut VectorcraftApp, id: &str, params: &serde_json::Value) -> Option<Result<serde_json::Value, String>> {
    match id {
        "automation.status" => Some(Ok(serde_json::json!({"port": app.automation_rt.port, "mcpBridgeAvailable": app.automation_rt.port.is_some()}))),
        "automation.stop" => {
            if app.ui.answering_control {
                return Some(Err("Disable access from the application UI".into()));
            }
            app.stop_control();
            Some(Ok(serde_json::json!({})))
        }
        "automation.start" => Some((|| {
            let port = params.get("port").and_then(serde_json::Value::as_u64).filter(|p| *p <= 65535).ok_or("port must be 0..65535")?;
            let ctx = app.automation_rt.ctx.clone().ok_or("wait for the first UI frame")?;
            app.start_control(port as u16, ctx)?;
            Ok(serde_json::json!({"port": app.automation_rt.port}))
        })()),
        _ => None,
    }
}

pub(crate) fn button(app: &mut VectorcraftApp, ui: &mut egui::Ui) {
    app.automation_rt.ctx = Some(ui.ctx().clone());
    let label = app.automation_rt.port.map_or_else(|| "API off".to_string(), |port| format!("API :{port}"));
    ui.menu_button(egui::RichText::new(label).strong(), |ui| {
        ui.label("Automation · TCP / MCP bridge");
        if let Some(port) = app.automation_rt.port {
            ui.label(format!("Listening: 127.0.0.1:{port}"));
            ui.label("MCP uses this endpoint through the CLI bridge.");
            ui.monospace(format!("Use the shared control protocol with its configured authentication token on port {port}"));
            if ui.button("Disable access").clicked() {
                app.stop_control();
            }
        } else {
            ui.add(egui::DragValue::new(&mut app.automation_rt.requested_port).range(1..=65535).prefix("Port "));
            if ui.add_enabled(app.control_available(), egui::Button::new("Enable loopback access")).clicked() {
                let result = app.start_control(app.automation_rt.requested_port, ui.ctx().clone());
                app.automation_rt.error = result.err().unwrap_or_default();
            }
        }
        if !app.automation_rt.error.is_empty() {
            ui.label(&app.automation_rt.error);
        }
    });
}

pub(crate) fn remember_context(app: &mut VectorcraftApp, ctx: &egui::Context) {
    app.automation_rt.ctx = Some(ctx.clone());
}
