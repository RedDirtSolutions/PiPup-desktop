//! The volume of the sound output, through PulseAudio or PipeWire's stand-in for it.

use gtk::glib;
use libpulse_binding::{
    callbacks::ListResult,
    context::{Context, FlagSet, State, subscribe::InterestMaskSet},
    volume::{ChannelVolumes, Volume as Level},
};
use libpulse_glib_binding::Mainloop;
use pipup_desktop_core::SystemVolume;
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

pub struct Volume {
    me: Weak<Self>,
    // the context has to go before the loop it runs in
    context: RefCell<Option<Context>>,
    mainloop: Option<Mainloop>,
    output: RefCell<Option<Output>>,
    is_asking: Cell<bool>,
}

struct Output {
    index: u32,
    levels: ChannelVolumes,
    muted: bool,
}

impl Volume {
    pub fn new() -> Rc<Self> {
        let made = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            mainloop: Mainloop::new(None),
            context: RefCell::default(),
            output: RefCell::default(),
            is_asking: Cell::default(),
        });
        made.connect();
        made
    }

    fn connect(&self) {
        let context = self.mainloop.as_ref().and_then(|m| Context::new(m, "PiPup-desktop"));
        let Some(mut context) = context else { return };
        // the library calls back while the context is in use, so everything here waits its turn
        let me = self.me.clone();
        context.set_state_callback(Some(Box::new(move || {
            let me = me.clone();
            glib::idle_add_local_once(move || _ = me.upgrade().inspect(|me| me.state_changed()));
        })));
        let me = self.me.clone();
        context.set_subscribe_callback(Some(Box::new(move |_, _, _| _ = me.upgrade().inspect(|me| me.ask_soon()))));
        let started = context.connect(None, FlagSet::NOAUTOSPAWN, None).is_ok();
        self.context.replace(Some(context));
        if !started {
            self.connect_later();
        }
    }

    fn connect_later(&self) {
        let me = self.me.clone();
        glib::timeout_add_local_once(Duration::from_secs(10), move || _ = me.upgrade().inspect(|me| me.connect()));
    }

    fn state_changed(&self) {
        let state = self.context.borrow().as_ref().map(Context::get_state);
        match state {
            Some(State::Ready) => {
                if let Some(context) = &mut *self.context.borrow_mut() {
                    context.subscribe(InterestMaskSet::SINK | InterestMaskSet::SERVER, |_| {});
                }
                self.ask();
            }
            Some(State::Failed | State::Terminated) => {
                self.output.replace(None);
                self.context.replace(None);
                self.connect_later();
            }
            _ => {}
        }
    }

    /// Changes come in bursts.
    fn ask_soon(&self) {
        if !self.is_asking.replace(true) {
            let me = self.me.clone();
            glib::timeout_add_local_once(Duration::from_millis(20), move || _ = me.upgrade().inspect(|me| me.ask()));
        }
    }

    fn ask(&self) {
        self.is_asking.set(false);
        let context = self.context.borrow();
        let Some(context) = context.as_ref().filter(|c| c.get_state() == State::Ready) else { return };
        let me = self.me.clone();
        context.introspect().get_sink_info_by_name("@DEFAULT_SINK@", move |answer| {
            let Some(me) = me.upgrade() else { return };
            match answer {
                ListResult::Item(sink) => _ = me.output.replace(Some(Output { index: sink.index, levels: sink.volume, muted: sink.mute })),
                ListResult::Error => _ = me.output.replace(None),
                ListResult::End => {}
            }
        });
    }

    pub fn get(&self) -> Option<SystemVolume> {
        let output = self.output.borrow();
        let output = output.as_ref()?;
        let level = f64::from(output.levels.max().0) / f64::from(Level::NORMAL.0);
        Some(SystemVolume { level: level.min(1.0), muted: output.muted, adjustable: true })
    }

    /// Keeps the balance between left and right.
    pub fn set(&self, level: f64) -> bool {
        let wanted = Level((level.clamp(0.0, 1.0) * f64::from(Level::NORMAL.0)).round() as u32);
        self.change(|output| {
            if output.levels.scale(wanted).is_none() {
                output.levels.set(output.levels.len(), wanted);
            }
        })
    }

    pub fn set_muted(&self, muted: bool) -> bool {
        self.change(|output| output.muted = muted)
    }

    fn change(&self, change: impl FnOnce(&mut Output)) -> bool {
        let (context, mut output) = (self.context.borrow(), self.output.borrow_mut());
        let (Some(context), Some(output)) = (&*context, &mut *output) else { return false };
        let (levels, muted) = (output.levels, output.muted);
        change(output);
        let mut ask = context.introspect();
        if output.levels != levels {
            ask.set_sink_volume_by_index(output.index, &output.levels, None);
        }
        if output.muted != muted {
            ask.set_sink_mute_by_index(output.index, output.muted, None);
        }
        true
    }
}
