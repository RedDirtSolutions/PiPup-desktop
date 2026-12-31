//! A box with exact limits, which GTK's own containers do not have.

use gtk::{glib, prelude::*, subclass::prelude::*};

mod imp {
    use super::*;
    use std::cell::{Cell, OnceCell, RefCell};

    #[derive(Default)]
    pub struct Fitted {
        pub child: OnceCell<gtk::Widget>,
        pub width: Cell<(i32, i32)>,
        pub height: Cell<Option<i32>>,
        pub given: Cell<(i32, i32)>,
        pub on_resize: RefCell<Option<std::rc::Rc<dyn Fn()>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Fitted {
        const NAME: &'static str = "PiPupFitted";
        type Type = super::Fitted;
        type ParentType = gtk::Widget;
        fn class_init(class: &mut Self::Class) {
            class.set_css_name("fitted");
        }
    }

    impl ObjectImpl for Fitted {
        fn dispose(&self) {
            if let Some(child) = self.child.get() {
                child.unparent();
            }
        }
    }

    impl Fitted {
        /// Nothing may move while GTK is laying out, so everyone hears of it a little later.
        pub fn tell(&self) {
            if let Some(on_resize) = self.on_resize.borrow().clone() {
                glib::idle_add_local_once(move || on_resize());
            }
        }

        fn wanted_width(&self) -> i32 {
            let Some(child) = self.child.get() else { return 0 };
            let (least, most) = self.width.get();
            let (min, natural, _, _) = child.measure(gtk::Orientation::Horizontal, -1);
            natural.clamp(least, most.max(least)).max(min)
        }
    }

    impl WidgetImpl for Fitted {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let width = self.wanted_width();
            if orientation == gtk::Orientation::Horizontal {
                return (width, width, -1, -1);
            }
            let Some(child) = self.child.get() else { return (0, 0, -1, -1) };
            let (min, natural, _, _) = child.measure(gtk::Orientation::Vertical, if for_size < width { width } else { for_size });
            let height = self.height.get().map_or(natural, |h| h.max(min));
            (height, height, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.child.get() {
                child.allocate(width, height, baseline, None);
            }
            if self.given.replace((width, height)) != (width, height) {
                self.tell();
            }
        }
    }
}

glib::wrapper! {
    /// As wide as its child wants to be, within a range; a child that wants more wraps. What sticks out is not drawn.
    pub struct Fitted(ObjectSubclass<imp::Fitted>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Fitted {
    pub fn new(child: &impl IsA<gtk::Widget>) -> Self {
        let made: Self = glib::Object::builder().property("overflow", gtk::Overflow::Hidden).build();
        child.set_parent(&made);
        made.imp().child.set(child.clone().upcast()).expect("it has no child yet");
        made
    }

    pub fn set_range(&self, least: i32, most: i32) {
        if self.imp().width.replace((least, most)) != (least, most) {
            self.queue_resize();
        }
    }

    pub fn set_size(&self, width: i32, height: i32) {
        self.set_range(width, width);
        if self.imp().height.replace(Some(height)) != Some(height) {
            self.queue_resize();
        }
    }

    /// For a change that is already certain, without waiting for GTK to draw it.
    pub fn has_changed(&self) {
        self.imp().tell();
    }

    /// Called after the size has changed.
    pub fn connect_resized(&self, f: impl Fn() + 'static) {
        self.imp().on_resize.replace(Some(std::rc::Rc::new(f)));
    }

    /// The size it is going to have, up to date with the latest changes.
    pub fn wanted(&self) -> (i32, i32) {
        let (_, width, _, _) = self.measure(gtk::Orientation::Horizontal, -1);
        let (_, height, _, _) = self.measure(gtk::Orientation::Vertical, width);
        (width, height)
    }
}
