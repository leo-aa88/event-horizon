//! Versioned, host-independent state and preset format.
//!
//! One canonical JSON document is used for CLAP state, both VST3 state
//! streams and `.eventhorizonpreset` files. It contains descriptors only:
//! normalized parameter values by stable key, locks, the mutation seed and
//! counter, and the four morph corners. It never contains audio (no delay,
//! grain or frozen-spectrum memory).
//!
//! Loading is transactional: a document is parsed and validated completely
//! into a new [`PluginState`] before anything is applied. Any error leaves
//! the caller's current state untouched.

use crate::params::{ParamId, ParamValues, DESCRIPTORS, PARAM_COUNT};
use crate::CLAP_ID;
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{json, Map, Value};
use std::fmt;

/// `format` value of a state document.
pub const STATE_FORMAT: &str = "event-horizon-state";
/// `format` value of a preset document.
pub const PRESET_FORMAT: &str = "event-horizon-preset";
/// Current (and only) schema version.
pub const STATE_VERSION: u64 = 1;
/// Largest accepted document in bytes.
pub const MAX_STATE_BYTES: usize = 256 * 1024;
/// Preset file extension (without the dot).
pub const PRESET_EXTENSION: &str = "eventhorizonpreset";
/// Longest accepted preset name/author in characters.
pub const MAX_NAME_CHARS: usize = 128;
/// Longest accepted preset description in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 2048;
/// Number of morph corners.
pub const CORNERS: usize = 4;

/// Everything a plugin instance persists.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginState {
    pub params: ParamValues,
    /// Per-parameter lock against Mutate and Morph.
    pub locks: [bool; PARAM_COUNT],
    pub mutation_seed: u32,
    pub mutation_counter: u32,
    /// Mutation intensity, `0..=1`.
    pub mutation_intensity: f64,
    /// Morph corner snapshots A, B, C, D (`None` = not captured yet).
    pub corners: [Option<ParamValues>; CORNERS],
    /// Morph pad position, each `0..=1`.
    pub xy: (f64, f64),
    /// Editor preference: advanced section open.
    pub advanced: bool,
}

/// Default lock set from the descriptor table.
pub fn default_locks() -> [bool; PARAM_COUNT] {
    std::array::from_fn(|i| DESCRIPTORS[i].locked_by_default)
}

impl Default for PluginState {
    fn default() -> Self {
        PluginState {
            params: ParamValues::default(),
            locks: default_locks(),
            mutation_seed: 1,
            mutation_counter: 0,
            mutation_intensity: 0.35,
            corners: [None; CORNERS],
            xy: (0.5, 0.5),
            advanced: false,
        }
    }
}

/// Why a document was rejected.
#[derive(Clone, Debug, PartialEq)]
pub enum StateError {
    /// Larger than [`MAX_STATE_BYTES`].
    TooLarge(usize),
    /// Not valid UTF-8 JSON (includes duplicate keys and non-finite numbers).
    Malformed(String),
    /// `format` is missing or names a different document type.
    WrongFormat,
    /// `plugin` is missing or names a different plugin.
    WrongPlugin,
    /// `version` is missing, not an integer, or not supported by this build.
    UnsupportedVersion,
    /// A known field has the wrong type or an impossible value.
    BadField(String),
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateError::TooLarge(n) => {
                write!(f, "document is {n} bytes; the limit is {MAX_STATE_BYTES}")
            }
            StateError::Malformed(e) => write!(f, "not a valid document: {e}"),
            StateError::WrongFormat => {
                write!(f, "not an Event Horizon document of the expected type")
            }
            StateError::WrongPlugin => write!(f, "document belongs to a different plugin"),
            StateError::UnsupportedVersion => {
                write!(
                    f,
                    "unsupported document version (this build reads version {STATE_VERSION})"
                )
            }
            StateError::BadField(name) => write!(f, "field `{name}` has the wrong type or value"),
        }
    }
}

impl std::error::Error for StateError {}

/// JSON value that refuses duplicate object keys, so a document can never
/// mean two different things depending on which duplicate a reader keeps.
#[derive(Clone, Debug, PartialEq)]
enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    fn get(&self, key: &str) -> Option<&J> {
        match self {
            J::Obj(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

struct JVisitor;

impl<'de> Visitor<'de> for JVisitor {
    type Value = J;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E>(self, v: bool) -> Result<J, E> {
        Ok(J::Bool(v))
    }

    fn visit_i64<E>(self, v: i64) -> Result<J, E> {
        Ok(J::Num(v as f64))
    }

    fn visit_u64<E>(self, v: u64) -> Result<J, E> {
        Ok(J::Num(v as f64))
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<J, E> {
        if v.is_finite() {
            Ok(J::Num(v))
        } else {
            Err(E::custom("non-finite number"))
        }
    }

    fn visit_str<E>(self, v: &str) -> Result<J, E> {
        Ok(J::Str(v.to_owned()))
    }

    fn visit_string<E>(self, v: String) -> Result<J, E> {
        Ok(J::Str(v))
    }

    fn visit_unit<E>(self) -> Result<J, E> {
        Ok(J::Null)
    }

    fn visit_none<E>(self) -> Result<J, E> {
        Ok(J::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<J, A::Error> {
        let mut out = Vec::new();
        while let Some(v) = seq.next_element::<J>()? {
            out.push(v);
        }
        Ok(J::Arr(out))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<J, A::Error> {
        let mut out: Vec<(String, J)> = Vec::new();
        while let Some(key) = map.next_key::<String>()? {
            if out.iter().any(|(k, _)| *k == key) {
                return Err(de::Error::custom(format!("duplicate key `{key}`")));
            }
            let value = map.next_value::<J>()?;
            out.push((key, value));
        }
        Ok(J::Obj(out))
    }
}

impl<'de> Deserialize<'de> for J {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<J, D::Error> {
        d.deserialize_any(JVisitor)
    }
}

fn parse(bytes: &[u8]) -> Result<J, StateError> {
    if bytes.len() > MAX_STATE_BYTES {
        return Err(StateError::TooLarge(bytes.len()));
    }
    let j: J = serde_json::from_slice(bytes).map_err(|e| StateError::Malformed(e.to_string()))?;
    match j {
        J::Obj(_) => Ok(j),
        _ => Err(StateError::Malformed("top level is not an object".into())),
    }
}

fn bad(name: &str) -> StateError {
    StateError::BadField(name.to_owned())
}

fn check_header(doc: &J, format: &str) -> Result<(), StateError> {
    match doc.get("format") {
        Some(J::Str(f)) if f == format => {}
        _ => return Err(StateError::WrongFormat),
    }
    match doc.get("plugin") {
        Some(J::Str(p)) if p == CLAP_ID => {}
        _ => return Err(StateError::WrongPlugin),
    }
    match doc.get("version") {
        Some(J::Num(v)) if *v == STATE_VERSION as f64 => Ok(()),
        _ => Err(StateError::UnsupportedVersion),
    }
}

fn num(v: &J, name: &str) -> Result<f64, StateError> {
    match v {
        J::Num(n) if n.is_finite() => Ok(*n),
        _ => Err(bad(name)),
    }
}

fn uint(v: &J, name: &str, max: f64) -> Result<u32, StateError> {
    let n = num(v, name)?;
    if n < 0.0 || n > max || n.fract() != 0.0 {
        return Err(bad(name));
    }
    Ok(n as u32)
}

/// Reads a `{key: normalized}` map. Unknown keys are tolerated, missing
/// known keys take their default, known keys must be finite numbers and are
/// clamped/rounded by the descriptor.
fn params_from(v: &J, name: &str) -> Result<ParamValues, StateError> {
    let J::Obj(map) = v else {
        return Err(bad(name));
    };
    let mut out = ParamValues::default();
    for (key, value) in map {
        if let Some(id) = ParamId::from_key(key) {
            let n = num(value, key)?;
            out.set(id, n);
        }
    }
    Ok(out)
}

fn params_to(values: &ParamValues) -> Value {
    let mut m = Map::new();
    for d in DESCRIPTORS.iter() {
        m.insert(d.key.to_owned(), json!(values.get(d.id)));
    }
    Value::Object(m)
}

impl PluginState {
    fn from_doc(doc: &J) -> Result<PluginState, StateError> {
        let mut st = PluginState::default();
        if let Some(p) = doc.get("params") {
            st.params = params_from(p, "params")?;
        }
        if let Some(l) = doc.get("locks") {
            let J::Arr(items) = l else {
                return Err(bad("locks"));
            };
            st.locks = [false; PARAM_COUNT];
            for item in items {
                let J::Str(key) = item else {
                    return Err(bad("locks"));
                };
                if let Some(id) = ParamId::from_key(key) {
                    st.locks[id.index()] = true;
                }
            }
        }
        if let Some(m) = doc.get("mutation") {
            if !matches!(m, J::Obj(_)) {
                return Err(bad("mutation"));
            }
            if let Some(v) = m.get("seed") {
                st.mutation_seed = uint(v, "mutation.seed", u32::MAX as f64)?;
            }
            if let Some(v) = m.get("counter") {
                st.mutation_counter = uint(v, "mutation.counter", u32::MAX as f64)?;
            }
            if let Some(v) = m.get("intensity") {
                st.mutation_intensity = num(v, "mutation.intensity")?.clamp(0.0, 1.0);
            }
        }
        if let Some(m) = doc.get("morph") {
            if !matches!(m, J::Obj(_)) {
                return Err(bad("morph"));
            }
            if let Some(v) = m.get("x") {
                st.xy.0 = num(v, "morph.x")?.clamp(0.0, 1.0);
            }
            if let Some(v) = m.get("y") {
                st.xy.1 = num(v, "morph.y")?.clamp(0.0, 1.0);
            }
            if let Some(c) = m.get("corners") {
                let J::Arr(items) = c else {
                    return Err(bad("morph.corners"));
                };
                if items.len() != CORNERS {
                    return Err(bad("morph.corners"));
                }
                for (slot, item) in st.corners.iter_mut().zip(items) {
                    *slot = match item {
                        J::Null => None,
                        J::Obj(_) => Some(params_from(item, "morph.corners")?),
                        _ => return Err(bad("morph.corners")),
                    };
                }
            }
        }
        if let Some(u) = doc.get("ui") {
            if !matches!(u, J::Obj(_)) {
                return Err(bad("ui"));
            }
            if let Some(v) = u.get("advanced") {
                let J::Bool(b) = v else {
                    return Err(bad("ui.advanced"));
                };
                st.advanced = *b;
            }
        }
        Ok(st)
    }

    fn to_value(&self) -> Value {
        let locks: Vec<&str> = DESCRIPTORS
            .iter()
            .filter(|d| self.locks[d.id.index()])
            .map(|d| d.key)
            .collect();
        let corners: Vec<Value> = self
            .corners
            .iter()
            .map(|c| c.as_ref().map(params_to).unwrap_or(Value::Null))
            .collect();
        json!({
            "format": STATE_FORMAT,
            "plugin": CLAP_ID,
            "version": STATE_VERSION,
            "params": params_to(&self.params),
            "locks": locks,
            "mutation": {
                "seed": self.mutation_seed,
                "counter": self.mutation_counter,
                "intensity": self.mutation_intensity,
            },
            "morph": { "x": self.xy.0, "y": self.xy.1, "corners": corners },
            "ui": { "advanced": self.advanced },
        })
    }

    /// Serializes to the canonical document. Allocates; never call on the
    /// audio thread.
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(&self.to_value()).expect("state serializes")
    }

    /// Parses and validates a state document. On any error nothing is
    /// returned, so the caller's state stays as it was.
    pub fn from_bytes(bytes: &[u8]) -> Result<PluginState, StateError> {
        let doc = parse(bytes)?;
        check_header(&doc, STATE_FORMAT)?;
        Self::from_doc(&doc)
    }
}

/// A preset: metadata plus a complete state.
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub name: String,
    pub description: String,
    pub author: String,
    pub state: PluginState,
}

fn text(doc: &J, key: &str, max: usize, required: bool) -> Result<String, StateError> {
    match doc.get(key) {
        Some(J::Str(s)) if s.chars().count() <= max => Ok(s.clone()),
        Some(_) => Err(bad(key)),
        None if required => Err(bad(key)),
        None => Ok(String::new()),
    }
}

impl Preset {
    /// Serializes to a `.eventhorizonpreset` document.
    pub fn to_bytes(&self) -> Vec<u8> {
        let v = json!({
            "format": PRESET_FORMAT,
            "plugin": CLAP_ID,
            "version": STATE_VERSION,
            "name": self.name,
            "description": self.description,
            "author": self.author,
            "state": self.state.to_value(),
        });
        serde_json::to_vec_pretty(&v).expect("preset serializes")
    }

    /// Parses and validates a preset document (transactional).
    pub fn from_bytes(bytes: &[u8]) -> Result<Preset, StateError> {
        let doc = parse(bytes)?;
        check_header(&doc, PRESET_FORMAT)?;
        let name = text(&doc, "name", MAX_NAME_CHARS, true)?;
        if name.trim().is_empty() {
            return Err(bad("name"));
        }
        let description = text(&doc, "description", MAX_DESCRIPTION_CHARS, false)?;
        let author = text(&doc, "author", MAX_NAME_CHARS, false)?;
        let state_doc = doc.get("state").ok_or_else(|| bad("state"))?;
        if !matches!(state_doc, J::Obj(_)) {
            return Err(bad("state"));
        }
        check_header(state_doc, STATE_FORMAT)?;
        Ok(Preset {
            name,
            description,
            author,
            state: PluginState::from_doc(state_doc)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> PluginState {
        let mut s = PluginState::default();
        for (i, id) in ParamId::ALL.iter().enumerate() {
            s.params.set(*id, (i as f64 * 0.137).fract());
        }
        s.locks[ParamId::Size.index()] = true;
        s.locks[ParamId::Mix.index()] = false;
        s.mutation_seed = 4_000_000_000;
        s.mutation_counter = 17;
        s.mutation_intensity = 0.8125;
        s.corners[0] = Some(ParamValues::default().with(ParamId::Decay, 45.0));
        s.corners[2] = Some(s.params);
        s.xy = (0.125, 0.875);
        s.advanced = true;
        s
    }

    fn doc(body: &str) -> Vec<u8> {
        format!(r#"{{"format":"{STATE_FORMAT}","plugin":"{CLAP_ID}","version":1{body}}}"#)
            .into_bytes()
    }

    #[test]
    fn roundtrip_is_exact() {
        let s = sample();
        let bytes = s.to_bytes();
        assert!(bytes.len() < 16 * 1024);
        let back = PluginState::from_bytes(&bytes).unwrap();
        assert_eq!(back, s);
        // Canonical: serializing again gives identical bytes.
        assert_eq!(back.to_bytes(), bytes);
        let d = PluginState::default();
        assert_eq!(PluginState::from_bytes(&d.to_bytes()).unwrap(), d);
    }

    #[test]
    fn missing_fields_default_and_unknown_keys_are_tolerated() {
        let s = PluginState::from_bytes(&doc("")).unwrap();
        assert_eq!(s, PluginState::default());
        let s = PluginState::from_bytes(&doc(
            r#","future_section":{"a":[1,2,{"b":null}]},"params":{"decay":0.25,"not_a_param":"x","other":3}"#,
        ))
        .unwrap();
        assert_eq!(s.params.get(ParamId::Decay), 0.25);
        assert_eq!(
            s.params.get(ParamId::Size),
            ParamValues::default().get(ParamId::Size)
        );
        assert_eq!(s.locks, default_locks());
    }

    #[test]
    fn out_of_range_values_are_clamped_and_stepped_values_rounded() {
        let s = PluginState::from_bytes(&doc(
            r#","params":{"decay":7.5,"mix":-3,"mode":0.52,"freeze":0.9}"#,
        ))
        .unwrap();
        assert_eq!(s.params.get(ParamId::Decay), 1.0);
        assert_eq!(s.params.get(ParamId::Mix), 0.0);
        assert_eq!(s.params.plain(ParamId::Mode), 5.0);
        assert_eq!(s.params.get(ParamId::Freeze), 1.0);
    }

    #[test]
    fn rejects_wrong_identity_type_and_version() {
        let ok = PluginState::default().to_bytes();
        let text = String::from_utf8(ok).unwrap();
        let cases = [
            (
                text.replace(STATE_FORMAT, PRESET_FORMAT),
                StateError::WrongFormat,
            ),
            (
                text.replace(CLAP_ID, "com.example.other"),
                StateError::WrongPlugin,
            ),
            (
                text.replace("\"version\": 1", "\"version\": 2"),
                StateError::UnsupportedVersion,
            ),
            (
                text.replace("\"version\": 1", "\"version\": 0"),
                StateError::UnsupportedVersion,
            ),
            (
                text.replace("\"version\": 1", "\"version\": \"1\""),
                StateError::UnsupportedVersion,
            ),
            (
                text.replace("\"version\": 1", "\"version\": 1.5"),
                StateError::UnsupportedVersion,
            ),
        ];
        for (t, want) in cases {
            assert_eq!(
                PluginState::from_bytes(t.as_bytes()).unwrap_err(),
                want,
                "{t}"
            );
        }
        assert_eq!(
            PluginState::from_bytes(br#"{"plugin":"x","version":1}"#).unwrap_err(),
            StateError::WrongFormat
        );
        assert_eq!(
            PluginState::from_bytes(
                format!(r#"{{"format":"{STATE_FORMAT}","version":1}}"#).as_bytes()
            )
            .unwrap_err(),
            StateError::WrongPlugin
        );
        assert_eq!(
            PluginState::from_bytes(
                format!(r#"{{"format":"{STATE_FORMAT}","plugin":"{CLAP_ID}"}}"#).as_bytes()
            )
            .unwrap_err(),
            StateError::UnsupportedVersion
        );
    }

    #[test]
    fn rejects_malformed_documents() {
        let malformed: Vec<Vec<u8>> = vec![
            b"".to_vec(),
            b"null".to_vec(),
            b"[]".to_vec(),
            b"42".to_vec(),
            b"{".to_vec(),
            b"\xff\xfe\x00".to_vec(),
            doc(r#","params":{"decay":0.1,"decay":0.9}"#),
            doc(r#","params":{},"params":{}"#),
            doc(r#","params":{"decay":1e999}"#),
            doc(r#","params":{"decay":NaN}"#),
            doc(r#","params":{"decay":Infinity}"#),
            format!(r#"{{"format":"{STATE_FORMAT}","format":"{STATE_FORMAT}","plugin":"{CLAP_ID}","version":1}}"#)
                .into_bytes(),
        ];
        for m in malformed {
            assert!(
                matches!(PluginState::from_bytes(&m), Err(StateError::Malformed(_))),
                "{:?} -> {:?}",
                String::from_utf8_lossy(&m),
                PluginState::from_bytes(&m)
            );
        }
        // Deep nesting is refused by the parser's recursion limit, not by a stack overflow.
        let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
        assert!(PluginState::from_bytes(doc(&format!(r#","x":{deep}"#)).as_slice()).is_err());
    }

    #[test]
    fn rejects_known_fields_of_the_wrong_type() {
        let bad_fields = [
            r#","params":[]"#,
            r#","params":{"decay":"long"}"#,
            r#","params":{"mode":true}"#,
            r#","params":{"mix":null}"#,
            r#","locks":{}"#,
            r#","locks":[1]"#,
            r#","mutation":3"#,
            r#","mutation":{"seed":-1}"#,
            r#","mutation":{"seed":1.5}"#,
            r#","mutation":{"seed":4294967296}"#,
            r#","mutation":{"counter":"3"}"#,
            r#","mutation":{"intensity":[]}"#,
            r#","morph":[]"#,
            r#","morph":{"x":"left"}"#,
            r#","morph":{"corners":{}}"#,
            r#","morph":{"corners":[null,null,null]}"#,
            r#","morph":{"corners":[null,null,null,null,null]}"#,
            r#","morph":{"corners":[null,null,null,7]}"#,
            r#","morph":{"corners":[null,null,null,{"decay":"x"}]}"#,
            r#","ui":7"#,
            r#","ui":{"advanced":1}"#,
        ];
        for b in bad_fields {
            assert!(
                matches!(
                    PluginState::from_bytes(&doc(b)),
                    Err(StateError::BadField(_))
                ),
                "{b} -> {:?}",
                PluginState::from_bytes(&doc(b))
            );
        }
    }

    #[test]
    fn size_limit_is_enforced_before_parsing() {
        let mut big = doc(r#","pad":""#);
        big.resize(MAX_STATE_BYTES + 1, b'a');
        assert_eq!(
            PluginState::from_bytes(&big).unwrap_err(),
            StateError::TooLarge(MAX_STATE_BYTES + 1)
        );
        // Exactly at the limit is parsed (and here is simply malformed).
        big.truncate(MAX_STATE_BYTES);
        assert!(matches!(
            PluginState::from_bytes(&big),
            Err(StateError::Malformed(_))
        ));
    }

    #[test]
    fn preset_roundtrip_and_type_separation() {
        let p = Preset {
            name: "Test \u{2728} preset".into(),
            description: "Line one\nline \"two\"".into(),
            author: "someone".into(),
            state: sample(),
        };
        let bytes = p.to_bytes();
        assert_eq!(Preset::from_bytes(&bytes).unwrap(), p);
        // A preset is not a state and a state is not a preset.
        assert_eq!(
            PluginState::from_bytes(&bytes).unwrap_err(),
            StateError::WrongFormat
        );
        assert_eq!(
            Preset::from_bytes(&p.state.to_bytes()).unwrap_err(),
            StateError::WrongFormat
        );

        let text = String::from_utf8(bytes).unwrap();
        let no_name = text.replace("\"name\": \"Test \u{2728} preset\",", "");
        assert_eq!(
            Preset::from_bytes(no_name.as_bytes()).unwrap_err(),
            StateError::BadField("name".into())
        );
        let long = text.replace("Test \u{2728} preset", &"n".repeat(MAX_NAME_CHARS + 1));
        assert_eq!(
            Preset::from_bytes(long.as_bytes()).unwrap_err(),
            StateError::BadField("name".into())
        );
        let inner_wrong = text.replacen(STATE_FORMAT, "something-else", 1);
        assert_eq!(
            Preset::from_bytes(inner_wrong.as_bytes()).unwrap_err(),
            StateError::WrongFormat
        );
    }

    #[test]
    fn document_contains_no_audio_and_stays_small() {
        let mut s = sample();
        for c in s.corners.iter_mut() {
            *c = Some(s.params);
        }
        let bytes = s.to_bytes();
        assert!(bytes.len() < 12 * 1024, "{}", bytes.len());
        let text = String::from_utf8(bytes).unwrap();
        for forbidden in ["buffer", "samples", "audio", "spectrum", "delay_line"] {
            assert!(!text.contains(forbidden), "{forbidden}");
        }
    }
}
