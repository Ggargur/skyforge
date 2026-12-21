//! Weather natives (`Weather`): scripts steer the sky's weather state, the
//! host shows it.
//!
//! The state ([`WeatherState`]) lives here so scripts read what they just
//! set and a save keeps it; the host takes it every frame
//! ([`Runtime::weather_state`]), advances it (transitions, the periodic
//! change) and puts it back ([`Runtime::set_weather_state`]). The host
//! also tells where the player is: the sky mode and the weathers the
//! place allows ([`Runtime::set_sky_place`]), which `FindWeather` picks
//! from.
//!
//! Semantics from the CK wiki's `Weather` script page: `SetActive(override,
//! accelerate)` fades to the weather, `ForceActive(override)` shows it at
//! once, `ReleaseOverride` ends an override, `GetCurrentWeather`,
//! `GetOutgoingWeather` (None outside a transition),
//! `GetCurrentWeatherTransition` (0..1, 1 when done), `GetSkyMode` (0 no
//! sky, 1 interior, 2 sky dome only, 3 full sky), `FindWeather(type)` (a
//! weather of the place with that classification) and `GetClassification`
//! (-1 none, 0 pleasant, 1 cloudy, 2 rainy, 3 snow).

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};
pub use sky_world::weather_state::WeatherState;

use crate::natives::{Native, boolean, int, lock, this_form};
use crate::runtime::Runtime;
use crate::state::State;

type Res = Result<Value, String>;

/// `GetSkyMode` values.
pub const SKY_MODE_NONE: i32 = 0;
pub const SKY_MODE_INTERIOR: i32 = 1;
pub const SKY_MODE_DOME_ONLY: i32 = 2;
pub const SKY_MODE_FULL: i32 = 3;

/// The weather side of the shared state.
#[derive(Debug, Default)]
pub(crate) struct WeatherData {
    pub(crate) state: WeatherState,
    /// What the host last reported: not saved, it reports again.
    pub(crate) sky_mode: i32,
    pub(crate) choices: Vec<GlobalFormId>,
    /// The classification of the weather last asked about (the record is
    /// parsed once, not at every condition).
    pub(crate) class_of: Option<(GlobalFormId, Option<i32>)>,
}

impl State {
    /// The classification of the current weather (`Weather.
    /// GetClassification`: 0 pleasant, 1 cloudy, 2 rainy, 3 snow); None
    /// without a weather or a class flag.
    pub(crate) fn current_weather_class(&mut self) -> Option<i32> {
        let weather = self.weather.state.current?;
        if let Some((id, class)) = self.weather.class_of
            && id == weather
        {
            return class;
        }
        let class = self
            .world
            .weather(weather)
            .ok()
            .and_then(|w| w.classification())
            .map(i32::from);
        self.weather.class_of = Some((weather, class));
        class
    }
}

fn this_weather(st: &mut State, c: &NativeCall<'_>) -> Result<GlobalFormId, String> {
    let id = this_form(c)?;
    if st.form_type(id) == "Weather" {
        Ok(id)
    } else {
        Err(format!("{id:?} is not a Weather"))
    }
}

fn classification(st: &State, id: GlobalFormId) -> i32 {
    st.world
        .weather(id)
        .ok()
        .and_then(|w| w.classification())
        .map_or(-1, i32::from)
}

fn set_active(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_weather(st, c)?;
    st.weather
        .state
        .set_active(id, boolean(c, 0, false), boolean(c, 1, false));
    Ok(Value::None)
}

fn force_active(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_weather(st, c)?;
    st.weather.state.force_active(id, boolean(c, 0, false));
    Ok(Value::None)
}

fn release_override(st: &mut State, _: &NativeCall<'_>) -> Res {
    st.weather.state.release_override();
    Ok(Value::None)
}

fn get_current(st: &mut State, _: &NativeCall<'_>) -> Res {
    let id = st.weather.state.current;
    Ok(id.map_or(Value::None, |id| st.form_value(id)))
}

fn get_outgoing(st: &mut State, _: &NativeCall<'_>) -> Res {
    let id = st.weather.state.outgoing;
    Ok(id.map_or(Value::None, |id| st.form_value(id)))
}

fn get_transition(st: &mut State, _: &NativeCall<'_>) -> Res {
    Ok(Value::Float(st.weather.state.transition))
}

fn get_sky_mode(st: &mut State, _: &NativeCall<'_>) -> Res {
    Ok(Value::Int(st.weather.sky_mode))
}

fn find_weather(st: &mut State, c: &NativeCall<'_>) -> Res {
    let class = int(c, 0, 0);
    let found = st
        .weather
        .choices
        .iter()
        .copied()
        .find(|&w| classification(st, w) == class);
    Ok(found.map_or(Value::None, |id| st.form_value(id)))
}

fn get_classification(st: &mut State, c: &NativeCall<'_>) -> Res {
    let id = this_weather(st, c)?;
    Ok(Value::Int(classification(st, id)))
}

/// The natives of this module, by `(class, function)`.
pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("Weather", "SetActive") => set_active,
        ("Weather", "ForceActive") => force_active,
        ("Weather", "ReleaseOverride") => release_override,
        ("Weather", "GetCurrentWeather") => get_current,
        ("Weather", "GetOutgoingWeather") => get_outgoing,
        ("Weather", "GetCurrentWeatherTransition") => get_transition,
        ("Weather", "GetSkyMode") => get_sky_mode,
        ("Weather", "FindWeather") => find_weather,
        ("Weather", "GetClassification") => get_classification,
        _ => return crate::natives_crime::function(class, name),
    })
}

impl Runtime {
    /// The weather of the sky as scripts and the host left it.
    pub fn weather_state(&self) -> WeatherState {
        lock(&self.shared).weather.state
    }

    /// The host's weather state after it advanced it.
    pub fn set_weather_state(&mut self, state: WeatherState) {
        lock(&self.shared).weather.state = state;
    }

    /// Where the player is: the sky mode (`GetSkyMode`) and the weathers
    /// the place allows (`FindWeather` picks from them, in order).
    pub fn set_sky_place(&mut self, sky_mode: i32, choices: &[GlobalFormId]) {
        let mut st = lock(&self.shared);
        st.weather.sky_mode = sky_mode;
        if st.weather.choices != choices {
            st.weather.choices = choices.to_vec();
        }
    }
}
