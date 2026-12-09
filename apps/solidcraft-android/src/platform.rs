//! Narrow JNI boundary for the Android system document picker and sharing sheet.
//! All modelling and application UI remain in the shared Rust app.

#[cfg(target_os = "android")]
use jni::objects::{JObject, JString, JValue};
#[cfg(target_os = "android")]
use jni::refs::Global;
#[cfg(target_os = "android")]
use jni::{jni_sig, jni_str};

#[cfg(target_os = "android")]
pub struct Bridge {
    app: winit::platform::android::activity::AndroidApp,
    vm: jni::JavaVM,
}

#[cfg(not(target_os = "android"))]
#[derive(Default)]
pub struct Bridge;

#[cfg(target_os = "android")]
impl Bridge {
    #[allow(unsafe_code)]
    pub fn new(app: winit::platform::android::activity::AndroidApp) -> Result<Self, String> {
        if app.vm_as_ptr().is_null() || app.activity_as_ptr().is_null() {
            return Err("The Android activity is unavailable".into());
        }
        // SAFETY: AndroidApp owns the activity and supplies the process JavaVM. Keeping
        // AndroidApp in this bridge keeps the borrowed activity valid for every JNI call.
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
        let bridge = Self { app, vm };
        bridge.call(|env, activity| env.call_method(activity, jni_str!("solidCraftReady"), jni_sig!(() -> bool), &[])?.z())?;
        Ok(bridge)
    }

    #[allow(unsafe_code)]
    fn call<T>(&self, f: impl FnOnce(&mut jni::Env<'_>, &JObject<'_>) -> jni::errors::Result<T>) -> Result<T, String> {
        self.vm
            .attach_current_thread(|env| {
                let raw = self.app.activity_as_ptr().cast();
                // SAFETY: This is AndroidApp's live, unowned global reference. as_cast_raw
                // borrows it; unlike Global::from_raw it never frees Android's reference.
                let activity = unsafe { env.as_cast_raw::<Global<JObject>>(&raw)? };
                f(env, activity.as_ref())
            })
            .map_err(|error: jni::errors::Error| format!("Android document service: {error}"))
    }

    pub fn request(&self, id: u64, request: &serde_json::Value) -> Result<(), String> {
        let id = i64::try_from(id).map_err(|_| "Too many Android document requests")?;
        let request = serde_json::to_string(request).map_err(|error| error.to_string())?;
        self.call(|env, activity| {
            let request = JString::from_str(env, request)?;
            env.call_method(
                activity,
                jni_str!("solidCraftRequest"),
                jni_sig!((long, JString) -> void),
                &[JValue::Long(id), JValue::Object(request.as_ref())],
            )?;
            Ok(())
        })
    }

    pub fn keyboard(&self, enabled: bool, password: bool, interrupt: bool) -> Result<(), String> {
        self.call(|env, activity| {
            env.call_method(
                activity,
                jni_str!("solidCraftKeyboard"),
                jni_sig!((bool, bool, bool) -> void),
                &[JValue::Bool(enabled), JValue::Bool(password), JValue::Bool(interrupt)],
            )?;
            Ok(())
        })
    }

    pub fn system_insets(&self) -> Result<Option<[i32; 4]>, String> {
        let text = self.call(|env, activity| {
            let result = env.call_method(activity, jni_str!("solidCraftSystemInsets"), jni_sig!(() -> JString), &[])?.l()?;
            if result.is_null() {
                return Ok(None);
            }
            Ok(Some(env.cast_local::<JString>(result)?.to_string()))
        })?;
        text.as_deref().map(parse_system_insets).transpose()
    }

    pub fn poll_text(&self) -> Result<Option<serde_json::Value>, String> {
        let text = self.call(|env, activity| {
            let result = env.call_method(activity, jni_str!("solidCraftPollText"), jni_sig!(() -> JString), &[])?.l()?;
            if result.is_null() {
                return Ok(None);
            }
            Ok(Some(env.cast_local::<JString>(result)?.to_string()))
        })?;
        text.map(|text| {
            if text.len() > 131_072 {
                return Err("The Android keyboard returned oversized text".into());
            }
            serde_json::from_str(&text).map_err(|error| format!("Invalid Android keyboard input: {error}"))
        })
        .transpose()
    }

    pub fn poll(&self) -> Result<Option<serde_json::Value>, String> {
        let text = self.call(|env, activity| {
            let result = env.call_method(activity, jni_str!("solidCraftPoll"), jni_sig!(() -> JString), &[])?.l()?;
            if result.is_null() {
                return Ok(None);
            }
            let result = env.cast_local::<JString>(result)?;
            Ok(Some(result.to_string()))
        })?;
        text.map(|text| {
            if text.len() > 32_768 {
                return Err("The Android document service returned an oversized response".into());
            }
            serde_json::from_str(&text).map_err(|error| format!("Invalid Android document response: {error}"))
        })
        .transpose()
    }
}

#[cfg(not(target_os = "android"))]
impl Bridge {
    pub fn system_insets(&self) -> Result<Option<[i32; 4]>, String> {
        Ok(None)
    }

    pub fn keyboard(&self, _: bool, _: bool, _: bool) -> Result<(), String> {
        Ok(())
    }
    pub fn poll_text(&self) -> Result<Option<serde_json::Value>, String> {
        Ok(None)
    }

    pub fn request(&self, _: u64, _: &serde_json::Value) -> Result<(), String> {
        Err("The system document picker requires Android".into())
    }

    pub fn poll(&self) -> Result<Option<serde_json::Value>, String> {
        Ok(None)
    }
}

#[cfg(any(target_os = "android", test))]
fn parse_system_insets(text: &str) -> Result<[i32; 4], String> {
    if text.len() > 128 {
        return Err("The Android window returned oversized insets".into());
    }
    let insets: [i32; 4] = serde_json::from_str(text).map_err(|error| format!("Invalid Android window insets: {error}"))?;
    if insets.iter().any(|inset| *inset < 0) {
        return Err("Android window insets must not be negative".into());
    }
    Ok(insets)
}

#[cfg(test)]
mod tests {
    use super::parse_system_insets;

    #[test]
    fn window_insets_preserve_physical_pixels_and_reject_malformed_snapshots() {
        assert_eq!(parse_system_insets("[0,48,0,64]").unwrap(), [0, 48, 0, 64]);
        assert_eq!(parse_system_insets("[18,0,0,900]").unwrap(), [18, 0, 0, 900]);
        assert_eq!(parse_system_insets("[0,0,0,0]").unwrap(), [0, 0, 0, 0]);
        for invalid in ["[]", "[0,0,0]", "[0,0,0,0,0]", "[-1,0,0,0]", "[0,0,0,2147483648]", "[0,0,0,1.5]", "null"] {
            assert!(parse_system_insets(invalid).is_err(), "{invalid}");
        }
        assert!(parse_system_insets(&" ".repeat(129)).is_err());
    }
}
