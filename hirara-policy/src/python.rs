//! Python binding. JSON strings cross the boundary so the Rust side never holds
//! Python objects; the lock is released while the engine works.

use crate::engine::{Config, Engine};
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use serde_json::Value;
use std::sync::Mutex;

fn parse(s: &str) -> PyResult<Value> {
    serde_json::from_str(s).map_err(|e| PyValueError::new_err(format!("invalid JSON: {e}")))
}

#[pyclass(name = "PolicyEngine", frozen)]
struct PyEngine(Mutex<Engine>);

impl PyEngine {
    fn with<T: Send>(
        &self,
        py: Python<'_>,
        f: impl FnOnce(&mut Engine) -> T + Send,
    ) -> PyResult<T> {
        py.detach(|| {
            let mut e = self
                .0
                .lock()
                .map_err(|_| PyRuntimeError::new_err("policy engine poisoned"))?;
            Ok(f(&mut e))
        })
    }
}

#[pymethods]
impl PyEngine {
    #[new]
    #[pyo3(signature = (config = None))]
    fn new(config: Option<&str>) -> PyResult<Self> {
        let config: Config = match config {
            None => Config::default(),
            Some(s) => serde_json::from_str(s)
                .map_err(|e| PyValueError::new_err(format!("policy config: {e}")))?,
        };
        Engine::new(config)
            .map(|e| PyEngine(Mutex::new(e)))
            .map_err(PyValueError::new_err)
    }

    fn evaluate(&self, py: Python<'_>, session: &str, tool: &str, args: &str) -> PyResult<String> {
        let args = parse(args)?;
        self.with(py, |e| e.evaluate(session, tool, &args).to_string())
    }

    fn register(
        &self,
        py: Python<'_>,
        request_id: &str,
        session: &str,
        tool: &str,
        args: &str,
    ) -> PyResult<()> {
        let args = parse(args)?;
        self.with(py, |e| e.register(request_id, session, tool, &args))?
            .map_err(PyValueError::new_err)
    }

    #[pyo3(signature = (request_id, session, tool, args, status, answer = None))]
    #[allow(clippy::too_many_arguments)] // mirrors the Python call; py is implicit there
    fn redeem(
        &self,
        py: Python<'_>,
        request_id: &str,
        session: &str,
        tool: &str,
        args: &str,
        status: &str,
        answer: Option<&str>,
    ) -> PyResult<Option<String>> {
        let args = parse(args)?;
        Ok(self
            .with(py, |e| {
                e.redeem(request_id, session, tool, &args, status, answer)
            })?
            .err())
    }

    fn observe(
        &self,
        py: Python<'_>,
        session: &str,
        tool: &str,
        args: &str,
        result: &str,
    ) -> PyResult<String> {
        let (args, result) = (parse(args)?, parse(result)?);
        self.with(py, |e| e.observe(session, tool, &args, result).to_string())
    }

    fn record(&self, py: Python<'_>, event: &str) -> PyResult<String> {
        let event = parse(event)?;
        self.with(py, |e| e.record(event))?
            .map_err(PyRuntimeError::new_err)
    }

    fn session(&self, py: Python<'_>, session: &str) -> PyResult<String> {
        self.with(py, |e| e.session(session).to_string())
    }

    fn clear_taint(&self, py: Python<'_>, session: &str) -> PyResult<()> {
        self.with(py, |e| e.clear_taint(session))
    }

    #[pyo3(signature = (n = 50))]
    fn recent_audit(&self, py: Python<'_>, n: usize) -> PyResult<String> {
        self.with(py, |e| Value::from(e.recent_audit(n)).to_string())
    }
}

#[pyfunction]
fn verify_audit(path: &str) -> PyResult<(String, u64)> {
    crate::audit::verify(std::path::Path::new(path)).map_err(PyValueError::new_err)
}

#[pyfunction]
fn digest(tool: &str, args: &str) -> PyResult<String> {
    Ok(crate::engine::digest(tool, &parse(args)?))
}

#[pymodule]
fn hirara_policy(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyEngine>()?;
    m.add_function(wrap_pyfunction!(verify_audit, m)?)?;
    m.add_function(wrap_pyfunction!(digest, m)?)?;
    Ok(())
}
