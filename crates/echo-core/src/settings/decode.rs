use super::{BTreeMap, Value, Warning};
use serde_json::Map;

pub(super) trait Decode: Sized {
    const RECOVER_ELEMENTS: bool = false;
    fn decode(value: &Value, warnings: &mut Vec<Warning>, path: &str) -> Option<Self>;
}

pub(super) fn field<T: Decode>(
    object: &Map<String, Value>,
    name: &str,
    default: T,
    warnings: &mut Vec<Warning>,
    parent: &str,
) -> T {
    let Some(value) = object.get(name) else {
        return default;
    };
    let path = if parent.is_empty() { name.into() } else { format!("{parent}.{name}") };
    T::decode(value, warnings, &path).unwrap_or_else(|| {
        warnings.push(Warning::InvalidField { path });
        default
    })
}

macro_rules! scalar {
    ($($ty:ty),*) => { $(impl Decode for $ty {
        fn decode(value: &Value, _: &mut Vec<Warning>, _: &str) -> Option<Self> {
            serde_json::from_value(value.clone()).ok()
        }
    })* };
}
scalar!(
    String,
    bool,
    i32,
    f64,
    crate::hub::Card,
    crate::hub::RatesChoice,
    crate::hub::PlayerChoice,
    crate::widgets::map::MapLocation
);

impl<T: Decode> Decode for Option<T> {
    fn decode(value: &Value, warnings: &mut Vec<Warning>, path: &str) -> Option<Self> {
        if value.is_null() {
            Some(None)
        } else {
            T::decode(value, warnings, path).map(Some)
        }
    }
}

impl<T: Decode + Default> Decode for Vec<T> {
    fn decode(value: &Value, warnings: &mut Vec<Warning>, path: &str) -> Option<Self> {
        let values = value.as_array()?;
        values
            .iter()
            .enumerate()
            .map(|(index, value)| {
                let path = format!("{path}[{index}]");
                match T::decode(value, warnings, &path) {
                    Some(value) => Some(value),
                    None if T::RECOVER_ELEMENTS => {
                        warnings.push(Warning::InvalidField { path });
                        Some(T::default())
                    }
                    None => None,
                }
            })
            .collect()
    }
}

impl<T: Decode> Decode for BTreeMap<String, T> {
    fn decode(value: &Value, warnings: &mut Vec<Warning>, path: &str) -> Option<Self> {
        let values = value.as_object()?;
        Some(
            values
                .iter()
                .filter_map(|(key, value)| {
                    let path = format!("{path}.{key}");
                    let decoded = T::decode(value, warnings, &path);
                    if decoded.is_none() {
                        warnings.push(Warning::InvalidField { path });
                    }
                    decoded.map(|value| (key.clone(), value))
                })
                .collect(),
        )
    }
}

impl Decode for Value {
    fn decode(value: &Value, _: &mut Vec<Warning>, _: &str) -> Option<Self> {
        Some(value.clone())
    }
}
