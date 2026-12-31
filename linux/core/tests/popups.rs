//! What a popup is, how long its clock runs and where it goes.

use pipup_desktop_core::*;
use std::collections::HashMap;

fn props(json: &str) -> PopupProps {
    PopupProps::from_json(json.as_bytes()).unwrap()
}

#[test]
fn defaults_match_the_tv_app() {
    let p = props("{}");
    assert_eq!((p.duration, p.position, p.title_size, p.message_size), (30, Position::TopRight, 16.0, 12.0));
    assert!(p.dismiss_screensaver && p.touch && p.media.is_none() && p.buttons.is_empty());
}

#[test]
fn positions_keep_their_protocol_order() {
    let names = ["TopRight", "TopLeft", "BottomRight", "BottomLeft", "Center", "TopCenter", "BottomCenter", "CenterLeft", "CenterRight"];
    for (index, name) in names.iter().enumerate() {
        assert_eq!(props(&format!(r#"{{"position": {index}}}"#)).position.name(), *name);
        assert_eq!(props(&format!(r#"{{"position": "{name}"}}"#)).position.name(), *name);
        assert_eq!(props(&format!(r#"{{"position": "{index}"}}"#)).position.name(), *name);
    }
}

#[test]
fn parses_the_street_camera_popup() {
    let p = props(
        r#"{"duration":600,"position":0,"id":"security_camera","title":"Street, front","padding":6,"titleSize":12,
            "stack":"vertical","somethingNew":{"a":1},
            "media":{"whep":{"uri":"http://go2rtc:1984/api/webrtc?src=ch2_sub","width":360,"height":295,"muted":true,
                             "poster":"http://frigate/latest.jpg"}}}"#,
    );
    let Some(Media::Whep(s)) = &p.media else { panic!("{:?}", p.media) };
    assert!(s.width == 360.0 && s.height == Some(295.0) && s.muted && s.poster.is_some());
    assert_eq!((p.stack_axis(), p.padding), (Some(StackAxis::Vertical), Some(6.0)));
}

#[test]
fn grid_drops_empty_tiles_and_stops_at_nine() {
    let items: Vec<_> = std::iter::once(r#"{"uri":""}"#.into()).chain((1..=12).map(|i| format!(r#"{{"uri":"http://x/{i}"}}"#))).collect();
    let p = props(&format!(r#"{{"media":{{"grid":{{"items":[{}],"fullscreen":true}}}}}}"#, items.join(",")));
    let Some(Media::Grid(g)) = &p.media else { panic!("{:?}", p.media) };
    assert!(g.tiles.len() == 9 && g.tiles[0].uri == "http://x/1" && g.columns() == 3 && p.covers_screen());
}

#[test]
fn rejects_bad_input() {
    for json in [
        "[]",
        "nonsense",
        "",
        r#"{"position":9}"#,
        r#"{"position":-1}"#,
        r#"{"duration":"soon"}"#,
        r#"{"titleSize":[1]}"#,
        r#"{"media":{"hologram":{}}}"#,
        r#"{"media":{"whep":{}}}"#,
        r#"{"buttons":[{"id":"x"}]}"#,
        r#"{"duration":1e300}"#,
        r#"{"duration":1e999}"#,
        r#"{"title":{"a":1}}"#,
        r#"{"clock":3}"#,
        r#"{"buttons":[1]}"#,
        r#"{"touch":"maybe"}"#,
    ] {
        assert!(PopupProps::from_json(json.as_bytes()).is_err(), "{json}");
    }
}

#[test]
fn resends_with_a_new_token_or_clock_count_as_the_same_popup() {
    let media = r#""media":{"grid":{"items":[{"uri":"a"}]}},"buttons":[{"id":"1","label":"x"}]"#;
    let a = props(&format!(r#"{{"id":"a","title":"t","duration":5,"callback":"http://h/1","clock":{{"seconds":1}},{media}}}"#));
    let b = props(&format!(r#"{{"id":"a","title":"t","duration":9,"callback":"http://h/2","clock":{{"seconds":4}},{media}}}"#));
    assert!(a.same_content(&b));
    assert!(!a.same_content(&props(r#"{"id":"a","title":"other"}"#)));
}

#[test]
fn snapshot_form_from_python_text() {
    let form = [
        ("duration", "15"),
        ("position", "3"),
        ("showProgress", "True"),
        ("titleSize", "18.0"),
        ("imageWidth", "640"),
        ("clock", "{'seconds': 3}"),
        ("opacity", "0.5"),
    ];
    let form: HashMap<_, _> = form.map(|(k, v)| (k.to_owned(), v.to_owned())).into();
    let p = PopupProps::from_form(&form, Some([1].into())).unwrap();
    assert_eq!((p.duration, p.position, p.show_progress, p.title_size, p.opacity), (15, Position::BottomLeft, true, 18.0, Some(0.5)));
    assert_eq!(p.media, Some(Media::Upload { data: [1].into(), width: 640.0 }));
}

fn report(seconds: i32, running: bool) -> ClockReport {
    ClockReport { seconds, running, max_ahead: 6 }
}

#[test]
fn clock_counts_until_the_limit() {
    let c = PopupClock::new(report(58, true), 0);
    assert_eq!((c.text(0).as_str(), c.text(3000).as_str()), ("0:58", "1:01"));
    assert_eq!(c.next_tick(3200), Some(4000));
    assert_eq!(c.seconds(60_000), 64);
    assert_eq!(c.next_tick(6000), None);
    assert_eq!(PopupClock::new(report(i32::MAX, true), 0).seconds(i64::MAX), i32::MAX);
}

#[test]
fn paused_clock_stands_still() {
    let c = PopupClock::new(report(3725, false), 0);
    assert_eq!(c.text(30_000), "1:02:05");
    assert_eq!(c.next_tick(0), None);
    assert_eq!(PopupClock::new(report(-5, false), 0).text(0), "0:00");
}

#[test]
fn small_differences_do_not_jump() {
    let mut c = PopupClock::new(report(10, true), 0);
    c.update(report(14, true), 5100);
    assert_eq!((c.seconds(5100), c.seconds(60_000)), (15, 20));
    c.update(report(100, true), 8000);
    assert_eq!(c.seconds(9000), 101);
    c.update(report(102, false), 10_000);
    assert_eq!(c.seconds(20_000), 102);
}

const AREA: Rect = Rect { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0 };

fn stack(position: Position, axis: StackAxis, sizes: &[(f64, f64)], area: Rect, scale: f64) -> Vec<Rect> {
    let item = |(i, s): (usize, &(f64, f64))| Item { key: i.to_string(), size: Size::new(s.0, s.1), position, axis: Some(axis) };
    let items: Vec<_> = sizes.iter().enumerate().map(item).collect();
    let frames = arrange(&items, area, scale);
    items.iter().map(|i| frames[&i.key]).collect()
}

fn contains(a: Rect, b: Rect) -> bool {
    b.x >= a.x && b.y >= a.y && b.max_x() <= a.max_x() && b.max_y() <= a.max_y()
}

#[test]
fn fixed_popups_sit_at_their_corner_with_the_tv_margin() {
    use Position::*;
    for (position, x, y) in [
        (TopRight, 1700.0, 960.0),
        (TopLeft, 20.0, 960.0),
        (BottomRight, 1700.0, 20.0),
        (BottomLeft, 20.0, 20.0),
        (Center, 860.0, 490.0),
        (TopCenter, 860.0, 960.0),
        (BottomCenter, 860.0, 20.0),
        (CenterLeft, 20.0, 490.0),
        (CenterRight, 1700.0, 490.0),
    ] {
        let item = Item { key: "a".into(), size: Size::new(200.0, 100.0), position, axis: None };
        assert_eq!(arrange(&[item], AREA, 1.0)["a"], Rect::new(x, y, 200.0, 100.0), "{position:?}");
    }
}

#[test]
fn stacks_grow_away_from_their_corner() {
    let down = stack(Position::TopRight, StackAxis::Vertical, &[(300.0, 200.0), (200.0, 100.0)], AREA, 1.0);
    assert_eq!((down[0].max_y(), down[1].max_y()), (1060.0, down[0].y - 12.0));
    assert_eq!((down[0].max_x(), down[1].max_x()), (1900.0, 1900.0));
    let left = stack(Position::BottomRight, StackAxis::Horizontal, &[(282.0, 250.0), (282.0, 250.0)], AREA, 1.0);
    assert_eq!((left[0].max_x(), left[1].max_x(), left[1].y), (1900.0, left[0].x - 12.0, 20.0));
}

#[test]
fn centred_stack_keeps_the_first_popup_centred() {
    let sizes = [(200.0, 100.0), (200.0, 60.0)];
    let down = stack(Position::CenterLeft, StackAxis::Vertical, &sizes, AREA, 1.0);
    assert_eq!((down[0].mid_y(), down[1].max_y()), (540.0, down[0].y - 12.0));
    let right = stack(Position::TopCenter, StackAxis::Horizontal, &sizes, AREA, 1.0);
    assert_eq!((right[0].mid_x(), right[1].x), (960.0, right[0].max_x() + 12.0));
}

#[test]
fn six_camera_tiles_fit_one_row_on_a_small_screen() {
    let screen = Rect::new(0.0, 0.0, 1440.0, 870.0);
    let s = scale(screen.size());
    assert_eq!(s, 0.75);
    for f in stack(Position::BottomRight, StackAxis::Horizontal, &[(282.0 * s, 250.0 * s); 6], screen, s) {
        assert!(f.y == 15.0 && contains(screen, f));
    }
}

#[test]
fn long_stacks_wrap_and_never_overlap_or_leave_the_screen() {
    for position in Position::ALL.into_iter().filter(|p| *p != Position::Center) {
        for axis in [StackAxis::Vertical, StackAxis::Horizontal] {
            let f = stack(position, axis, &[(400.0, 250.0); 6], AREA, 1.0);
            for (i, a) in f.iter().enumerate() {
                assert!(contains(AREA, *a), "{position:?} {axis:?}");
                for b in &f[i + 1..] {
                    assert!(a.max_x() <= b.x || b.max_x() <= a.x || a.max_y() <= b.y || b.max_y() <= a.y, "{position:?} {axis:?}");
                }
            }
        }
    }
}

#[test]
fn fixed_popups_do_not_push_stacks() {
    let item = |key: &str, axis| Item { key: key.into(), size: Size::new(100.0, 100.0), position: Position::TopRight, axis };
    let f = arrange(&[item("fixed", None), item("stacked", Some(StackAxis::Vertical))], AREA, 1.0);
    assert_eq!(f["fixed"], f["stacked"]);
}

#[test]
fn centre_and_full_screen_never_stack() {
    assert_eq!(props(r#"{"stack":"Vertical"}"#).stack_axis(), Some(StackAxis::Vertical));
    assert_eq!(props(r#"{"stack":"Vertical","position":4}"#).stack_axis(), None);
    assert_eq!(props(r#"{"stack":"Vertical","fullscreen":true}"#).stack_axis(), None);
}

#[test]
fn dragged_popup_holds_its_nearest_corner_and_stays_in_view() {
    let dropped = Rect::new(1500.0, 700.0, 300.0, 200.0);
    let p = Placement::of(dropped, AREA, "s".into());
    assert_eq!(p.frame(dropped.size(), AREA), dropped);
    let grown = p.frame(Size::new(500.0, 400.0), AREA);
    assert_eq!((grown.max_x(), grown.max_y()), (dropped.max_x(), dropped.max_y()));
    let small = Rect::new(-800.0, 100.0, 800.0, 500.0);
    let moved = Placement::of(Rect::new(900.0, 500.0, 300.0, 200.0), AREA, "s".into()).frame(Size::new(300.0, 200.0), small);
    assert!(contains(small, moved));
}
