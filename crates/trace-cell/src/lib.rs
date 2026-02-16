use std::{
    backtrace::Backtrace,
    mem::forget,
    panic::Location,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

#[derive(Debug, Clone)]
pub struct TraceRecords {
    id: usize,
    records: Vec<TraceRecord>,
}

impl TraceRecords {
    pub fn get(&self, id: TraceCellId) -> Option<&TraceRecord> {
        if self.id != id.scope_id {
            return None;
        }

        self.records.get(id.index)
    }

    pub fn iter(&self) -> impl Iterator<Item = &TraceRecord> {
        self.records.iter()
    }
}

static SCOPE: Mutex<Option<TraceRecords>> = Mutex::new(None);
static SCOPE_SERIAL: AtomicUsize = AtomicUsize::new(0);

pub struct TracingScope {}

impl TracingScope {
    pub fn enter() -> Self {
        let mut current = SCOPE.lock().unwrap();

        assert!(
            current.is_none(),
            "A tracing scope was already initialized."
        );

        let id = SCOPE_SERIAL.fetch_add(1, Ordering::Relaxed);
        let data = TraceRecords {
            id,
            records: Vec::new(),
        };

        *current = Some(data);

        TracingScope {}
    }

    pub fn snapshot(&self) -> TraceRecords {
        let current = SCOPE.lock().unwrap();
        current.clone().unwrap()
    }

    pub fn snapshot_of(&self, id: TraceCellId) -> Option<TraceRecord> {
        let current = SCOPE.lock().unwrap();
        let records = current.as_ref().unwrap();
        records.get(id).cloned()
    }

    pub fn exit(self) -> TraceRecords {
        forget(self);
        let mut current = SCOPE.lock().unwrap();
        current.take().unwrap()
    }
}

impl Drop for TracingScope {
    fn drop(&mut self) {
        let mut current = SCOPE.lock().unwrap();
        *current = None;
    }
}

#[derive(Debug, Clone)]
pub struct TraceRecord {
    created_location: &'static Location<'static>,
    created_backtrace: Arc<Backtrace>,
    dropped_backtraces: Vec<Arc<Backtrace>>,
}

impl TraceRecord {
    pub fn created_location(&self) -> &Location<'static> {
        &self.created_location
    }

    pub fn created_backtrace(&self) -> &Backtrace {
        &self.created_backtrace
    }

    pub fn dropped_locations(&self) -> impl Iterator<Item = &Backtrace> {
        self.dropped_backtraces.iter().map(|v| &**v)
    }

    pub fn drop_count(&self) -> usize {
        self.dropped_backtraces.len()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TraceCellId {
    scope_id: usize,
    index: usize,
}

#[derive(Debug)]
pub struct TraceCell<T> {
    id: TraceCellId,
    value: T,
}

impl<T> TraceCell<T> {
    #[track_caller]
    pub fn new(value: T) -> TraceCell<T> {
        let mut current = SCOPE.lock().unwrap();
        let scope = current
            .as_mut()
            .expect("`TraceCell::new` was called outside tracing scope.");

        let location = Location::caller();
        let backtrace = Backtrace::capture();
        let record = TraceRecord {
            created_location: location,
            created_backtrace: Arc::new(backtrace),
            dropped_backtraces: Vec::new(),
        };

        let index = scope.records.len();
        scope.records.push(record);

        let id = TraceCellId {
            scope_id: scope.id,
            index,
        };
        TraceCell { id, value }
    }

    pub fn id(&self) -> TraceCellId {
        self.id
    }
}

impl<T> Drop for TraceCell<T> {
    #[track_caller]
    fn drop(&mut self) {
        let mut current = SCOPE.lock().unwrap();
        let Some(scope) = current.iter_mut().find(|s| s.id == self.id.scope_id) else {
            // the cell dropped outside the scope.
            return;
        };
        let backtrace = Backtrace::capture();
        scope.records[self.id.index]
            .dropped_backtraces
            .push(Arc::new(backtrace));
    }
}

impl<T: Clone> Clone for TraceCell<T> {
    #[track_caller]
    fn clone(&self) -> Self {
        Self::new(self.value.clone())
    }
}

impl<T> std::ops::Deref for TraceCell<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.value
    }
}

impl<T> std::ops::DerefMut for TraceCell<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.value
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test() {
        let file = std::file!();
        // do not modify below
        let line = std::line!();
        let scope = TracingScope::enter();
        // line: 2
        let cell = TraceCell::new(1) /* line: 3 */;
        // line: 4
        let cloned = cell.clone() /* line: 5 */;
        // line: 6
        let id = cell.id();
        let id_cloned = cloned.id();
        // line: 9
        drop(cell) /* line: 10 */;
        let records = scope.exit();
        drop(cloned) /* line: 12 */;

        let record = records.get(id).unwrap();
        let record_cloned = records.get(id_cloned).unwrap();

        assert_eq!(record.created_location.file(), file);
        assert_eq!(record.created_location.line() - line, 3);
        assert_eq!(record.drop_count(), 1);

        assert_eq!(record_cloned.created_location.file(), file);
        assert_eq!(record_cloned.created_location.line() - line, 5);
        assert_eq!(record_cloned.drop_count(), 0);
    }
}
