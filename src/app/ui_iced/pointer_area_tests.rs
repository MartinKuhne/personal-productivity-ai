//! Unit and `iced_test::Simulator` tests for [`super`] zero-message pointer widgets.

use super::{CursorSlot, cursor_tracker, pointer_press_area};
use iced::widget::{Space, container};
use iced::{Element, Event, Length, Point, Size, mouse};
use iced_test::Simulator;

#[derive(Clone, Debug, PartialEq)]
enum TestMsg {
    Left(Point),
    Right(Point),
    Moved(Point),
    Released,
}

fn fill_box() -> Element<'static, TestMsg> {
    container(Space::new().width(Length::Fill).height(Length::Fill))
        .width(Length::Fixed(200.0))
        .height(Length::Fixed(120.0))
        .into()
}

#[test]
fn cursor_slot_round_trips_finite_points_and_none() {
    let slot = CursorSlot::new();
    assert_eq!(slot.get(), None);

    let pt = Point::new(123.5, -42.25);
    slot.set(Some(pt));
    assert_eq!(slot.get(), Some(pt));

    let clone = slot.clone();
    assert_eq!(clone.get(), Some(pt));

    clone.set(None);
    assert_eq!(slot.get(), None);

    // Non-finite values collapse cleanly to None instead of colliding with NONE_SENTINEL.
    slot.set(Some(Point::new(f32::NAN, 10.0)));
    assert_eq!(slot.get(), None);
    slot.set(Some(Point::new(f32::INFINITY, 10.0)));
    assert_eq!(slot.get(), None);
}

#[test]
fn cursor_tracker_records_motion_and_leave_with_zero_messages() {
    let slot = CursorSlot::new();
    let root: Element<'_, TestMsg> = cursor_tracker(fill_box(), slot.clone()).into();
    let mut sim = Simulator::with_size(
        iced_test::core::Settings::default(),
        Size::new(200.0, 120.0),
        root,
    );

    let p1 = Point::new(40.0, 25.0);
    let p2 = Point::new(150.0, 90.0);
    sim.point_at(p1);
    let _ = sim.simulate([Event::Mouse(mouse::Event::CursorMoved { position: p1 })]);
    assert_eq!(slot.get(), Some(p1));

    sim.point_at(p2);
    let _ = sim.simulate([Event::Mouse(mouse::Event::CursorMoved { position: p2 })]);
    assert_eq!(slot.get(), Some(p2));

    let _ = sim.simulate([Event::Mouse(mouse::Event::CursorLeft)]);
    assert_eq!(slot.get(), None);

    let messages: Vec<TestMsg> = sim.into_messages().collect();
    assert!(
        messages.is_empty(),
        "CursorTracker must emit zero messages, got {messages:?}"
    );
}

#[test]
fn pointer_press_area_emits_zero_messages_on_idle_move_and_captures_clicks() {
    let root: Element<'_, TestMsg> = pointer_press_area(fill_box())
        .on_press(TestMsg::Left)
        .on_right_press(TestMsg::Right)
        .on_move_when(false, TestMsg::Moved)
        .on_release(TestMsg::Released)
        .into();

    let mut sim = Simulator::with_size(
        iced_test::core::Settings::default(),
        Size::new(200.0, 120.0),
        root,
    );

    let hover = Point::new(50.0, 30.0);
    sim.point_at(hover);
    let _ = sim.simulate([Event::Mouse(mouse::Event::CursorMoved { position: hover })]);
    let _ = sim.simulate([Event::Mouse(mouse::Event::CursorMoved {
        position: Point::new(80.0, 60.0),
    })]);

    let left_pt = Point::new(80.0, 60.0);
    sim.point_at(left_pt);
    let _ = sim.simulate([Event::Mouse(mouse::Event::ButtonPressed(
        mouse::Button::Left,
    ))]);

    let right_pt = Point::new(110.0, 75.0);
    sim.point_at(right_pt);
    let _ = sim.simulate([Event::Mouse(mouse::Event::ButtonPressed(
        mouse::Button::Right,
    ))]);

    let messages: Vec<TestMsg> = sim.into_messages().collect();
    assert_eq!(
        messages,
        vec![TestMsg::Left(left_pt), TestMsg::Right(right_pt)],
        "idle hover must emit zero messages while presses capture exact points"
    );
}

#[test]
fn pointer_press_area_emits_moves_and_release_only_when_capturing() {
    let root: Element<'_, TestMsg> = pointer_press_area(fill_box())
        .on_move_when(true, TestMsg::Moved)
        .on_release(TestMsg::Released)
        .into();

    let mut sim = Simulator::with_size(
        iced_test::core::Settings::default(),
        Size::new(200.0, 120.0),
        root,
    );

    let moved = Point::new(90.0, 45.0);
    sim.point_at(moved);
    let _ = sim.simulate([Event::Mouse(mouse::Event::CursorMoved { position: moved })]);
    let _ = sim.simulate([Event::Mouse(mouse::Event::ButtonReleased(
        mouse::Button::Left,
    ))]);

    let messages: Vec<TestMsg> = sim.into_messages().collect();
    assert_eq!(messages, vec![TestMsg::Moved(moved), TestMsg::Released]);
}
