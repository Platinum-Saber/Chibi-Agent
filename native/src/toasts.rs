//! Windows notifications through WinRT from Rust (branch rust/everything), mirroring
//! notifywatch.WinToasts: the access status and the toast listing. Only toasts whose key isn't
//! in `skip` get their app name and text read (each is a cross-process call); the rest come
//! back with just their id and time, which is all NotifyWatch.poll looks at for seen toasts.

use std::collections::HashSet;

use pyo3::exceptions::PyOSError;
use pyo3::prelude::*;
use windows::UI::Notifications::Management::UserNotificationListener;
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds};

fn err(e: windows::core::Error) -> PyErr {
    PyOSError::new_err(format!("WinRT: {e}"))
}

/// UserNotificationListenerAccessStatus as an int (0 unspecified, 1 allowed, 2 denied).
#[pyfunction]
pub fn toast_access(py: Python<'_>) -> PyResult<i32> {
    py.allow_threads(|| {
        let l = UserNotificationListener::Current().map_err(err)?;
        Ok(l.GetAccessStatus().map_err(err)?.0)
    })
}

/// (id, created unix seconds, app, texts): app and texts are None for a key in `skip` and for a
/// toast without app info or a generic binding (Python skips those too).
type Toast = (u32, f64, Option<String>, Option<Vec<String>>);

#[pyfunction]
pub fn toast_list(py: Python<'_>, skip: HashSet<String>) -> PyResult<Vec<Toast>> {
    py.allow_threads(|| {
        let l = UserNotificationListener::Current().map_err(err)?;
        let list = l.GetNotificationsAsync(NotificationKinds::Toast).map_err(err)?.get().map_err(err)?;
        let generic = KnownNotificationBindings::ToastGeneric().map_err(err)?;
        let mut out = Vec::with_capacity(list.Size().unwrap_or(0) as usize);
        for n in list {
            let Ok(id) = n.Id() else { continue };
            let Ok(t) = n.CreationTime() else { continue };
            // DateTime: 100 ns ticks since 1601-01-01 UTC
            let created = t.UniversalTime as f64 / 1e7 - 11_644_473_600.0;
            let key = format!("{}:{}", id, created.trunc() as i64);
            if skip.contains(&key) {
                out.push((id, created, None, None));
                continue;
            }
            let detail = (|| -> windows::core::Result<(String, Vec<String>)> {
                let binding = n.Notification()?.Visual()?.GetBinding(&generic)?;
                let texts = binding.GetTextElements()?.into_iter().map(|e| e.Text().map(|s| s.to_string()))
                    .collect::<windows::core::Result<Vec<_>>>()?;
                let app = n.AppInfo()?.DisplayInfo()?.DisplayName()?.to_string();
                Ok((app, texts))
            })();
            match detail {
                Ok((app, texts)) => out.push((id, created, Some(app), Some(texts))),
                Err(_) => continue, // no app info or generic binding: nothing to label
            }
        }
        Ok(out)
    })
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(toast_access, m)?)?;
    m.add_function(wrap_pyfunction!(toast_list, m)?)?;
    Ok(())
}
