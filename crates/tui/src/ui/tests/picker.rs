use super::*;
use crate::app::{Notice, Overlay};
use streamer_core::renderer::Renderer;
use streamer_core::upnp::{AvTransport, Service, ServiceKind};

fn speaker(name: &str, model: &str) -> Renderer {
    let service = Service {
        service_type: "urn:schemas-upnp-org:service:AVTransport:1".to_string(),
        kind: ServiceKind::AVTransport,
        version: 1,
        service_id: String::new(),
        scpd_url: "http://192.0.2.5/scpd".to_string(),
        control_url: "http://192.0.2.5/ctl".to_string(),
        event_sub_url: None,
    };
    Renderer {
        name: name.to_string(),
        model: Some(model.to_string()),
        uuid: name.to_string(),
        address: "192.0.2.5".to_string(),
        location: "http://192.0.2.5/desc.xml".to_string(),
        transport: AvTransport::new(&service, "192.0.2.5").unwrap(),
        volume: None,
        connection: None,
        local: None,
    }
}

#[test]
fn the_picker_lists_the_speakers_and_marks_the_selected_row() {
    let mut app = app();
    *app.player.renderers_mut() = vec![speaker("Kitchen", "Model K"), speaker("Den", "Model D")];
    app.overlay = Overlay::Picker(1);
    let screen = render(&mut app, 100, 20);
    assert!(screen.contains("Renderers"), "{screen}");
    assert!(
        screen.contains("Kitchen") && screen.contains("Model K"),
        "{screen}"
    );
    let den = screen
        .lines()
        .find(|l| l.contains("Den"))
        .expect("a row for Den");
    assert!(den.contains("> "), "the selected row is marked: {den:?}");
    let kitchen = screen.lines().find(|l| l.contains("Kitchen")).unwrap();
    assert!(!kitchen.contains("> "), "{kitchen:?}");
}

#[test]
fn a_row_past_the_end_selects_the_last_speaker() {
    let mut app = app();
    *app.player.renderers_mut() = vec![speaker("Kitchen", "Model K")];
    app.overlay = Overlay::Picker(9);
    let screen = render(&mut app, 100, 20);
    let kitchen = screen.lines().find(|l| l.contains("Kitchen")).unwrap();
    assert!(kitchen.contains("> "), "{kitchen:?}");
}

#[test]
fn an_error_notice_is_red_and_a_notice_is_green() {
    let mut app = app();
    app.notice = Some(Notice::new("It did not work", true));
    let cells = render_cells(&mut app, 100, 20);
    assert_eq!(
        colour_of(&cells, "It did not work", 0),
        Some(ratatui::style::Color::Red)
    );
    app.notice = Some(Notice::new("It worked", false));
    let cells = render_cells(&mut app, 100, 20);
    assert_eq!(
        colour_of(&cells, "It worked", 0),
        Some(ratatui::style::Color::Green)
    );
}
