//! The JNI side of the timer notification (see `timer_notice.rs`): `TimerNative.kt` calls in, and `show` calls
//! `TimerNative.render`. Works in a process in which only the notification's receiver runs, so nothing here or in
//! what it calls may need an activity, `ndk-context` or an `AppHandle`.

use std::path::PathBuf;
use std::sync::OnceLock;

use jni::errors::LogErrorAndDefault;
use jni::objects::{JClass, JObject, JString};
use jni::refs::Global;
use jni::strings::JNIStr;
use jni::sys::{jboolean, jint, jlong};
use jni::{jni_sig, jni_str, Env, EnvUnowned, JValue, JavaVM};

use crate::timer_notice::{self, Op, Outcome, Tap, TimerNotice};

/// The VM and the Kotlin class, kept from the first call in: a Rust thread cannot look up the app's classes.
static TARGET: OnceLock<(JavaVM, Global<JClass<'static>>)> = OnceLock::new();

fn remember(env: &mut Env<'_>, class: &JClass<'_>) -> jni::errors::Result<()> {
    if TARGET.get().is_none() {
        let target = (env.get_java_vm()?, env.new_global_ref(class)?);
        let _ = TARGET.set(target);
    }
    Ok(())
}

#[no_mangle]
pub extern "system" fn Java_com_zeima_zeima_TimerNative_attach<'l>(
    mut env: EnvUnowned<'l>,
    class: JClass<'l>,
) {
    env.with_env(|env| remember(env, &class))
        .resolve::<LogErrorAndDefault>();
}

/// `op` is `pause`, `resume`, `stop` or `refresh`; `last_try`: the tap is dropped if not saved now. Returns 0 done, 1 unchanged, 2 refused, 3 try again.
#[no_mangle]
pub extern "system" fn Java_com_zeima_zeima_TimerNative_act<'l>(
    mut env: EnvUnowned<'l>,
    class: JClass<'l>,
    data_dir: JString<'l>,
    op: JString<'l>,
    entry_id: JString<'l>,
    at: jlong,
    last_try: jboolean,
) -> jint {
    // A failure on the way must not look like success.
    let mut result: jint = 3;
    env.with_env(|env| -> jni::errors::Result<()> {
        remember(env, &class)?;
        let data_dir = PathBuf::from(data_dir.try_to_string(env)?);
        let op = op.try_to_string(env)?;
        let entry_id = entry_id.try_to_string(env)?;
        let parsed = Op::parse(&op);
        if parsed.is_none() && op != "refresh" {
            result = 1;
            return Ok(());
        }
        let tap = parsed.map(|op| Tap {
            op,
            entry_id,
            at,
            last_try,
        });
        let outcome = tauri::async_runtime::block_on(timer_notice::act(&data_dir, tap));
        result = match outcome {
            Outcome::Done => 0,
            Outcome::Unchanged => 1,
            Outcome::Refused => 2,
            Outcome::Retry => 3,
        };
        Ok(())
    })
    .resolve::<LogErrorAndDefault>();
    result
}

/// `TimerNative.lost`: a tap that is dropped without having been run.
#[no_mangle]
pub extern "system" fn Java_com_zeima_zeima_TimerNative_lost<'l>(
    mut env: EnvUnowned<'l>,
    class: JClass<'l>,
    op: JString<'l>,
    at: jlong,
    de: jboolean,
    tz: JString<'l>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        remember(env, &class)?;
        if let Some(op) = Op::parse(&op.try_to_string(env)?) {
            timer_notice::lost(op, at, de, tz.try_to_string(env)?);
        }
        Ok(())
    })
    .resolve::<LogErrorAndDefault>();
}

/// Hands the state to `TimerNative.render`; `None` removes the notification.
pub fn show(notice: Option<&TimerNotice>) {
    if let Ok(json) = notice.map(serde_json::to_string).transpose() {
        call(jni_str!("render"), json);
    }
}

/// A message about a tap, in its own notification (`TimerNative.alert`): `own` is the tap's time for one that
/// stays, `None` the "not saved yet" one, which a `None` message removes.
pub fn alert(own: Option<i64>, message: Option<(&str, bool)>) {
    let json = message.map(|(text, de)| {
        let channel = if de { "Laufender Timer" } else { "Running timer" };
        serde_json::json!({ "text": text, "channelName": channel, "tag": own.map(|at| at.to_string()) })
            .to_string()
    });
    call(jni_str!("alert"), json);
}

fn call(method: &JNIStr, json: Option<String>) {
    // Not attached yet: nothing has been shown by this process, and the start of the app refreshes.
    let Some((vm, class)) = TARGET.get() else {
        return;
    };
    let shown = vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let json = match &json {
            Some(json) => JObject::from(env.new_string(json)?),
            None => JObject::null(),
        };
        let called = env.call_static_method(
            class,
            method,
            jni_sig!("(Ljava/lang/String;)V"),
            &[JValue::Object(&json)],
        );
        if env.exception_check() {
            env.exception_clear();
        }
        called.map(drop)
    });
    if shown.is_err() {
        eprintln!("timer notification could not be shown");
    }
}
