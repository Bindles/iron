//! A small, store-neutral soft-delete contract.
//!
//! A row is soft-deleted when it carries a deletion timestamp. The core does
//! not know a database, a clock or an ORM: an adapter reads and writes the
//! timestamp, and this crate supplies the common rules and scopes.
//!
//! ```
//! use iron_soft_delete::{filter, Scope, SoftDelete};
//!
//! #[derive(Default)]
//! struct Post {
//!     title: String,
//!     deleted_at: Option<String>,
//! }
//!
//! impl SoftDelete for Post {
//!     fn deleted_at(&self) -> Option<&str> {
//!         self.deleted_at.as_deref()
//!     }
//!
//!     fn set_deleted_at(&mut self, deleted_at: Option<String>) {
//!         self.deleted_at = deleted_at;
//!     }
//! }
//!
//! let mut post = Post { title: "Hello".into(), ..Post::default() };
//! assert!(post.is_active());
//! assert!(post.soft_delete("2026-12-13T12:00:00Z"));
//! assert!(post.is_deleted());
//!
//! let visible = filter(vec![post], Scope::Active);
//! assert!(visible.is_empty());
//! ```
#![forbid(unsafe_code)]
#![deny(missing_docs)]

/// A model that stores a deletion timestamp.
///
/// Only two methods are required. The default methods supply idempotent
/// delete and restore behavior, so every adapter follows the same rules:
///
/// - Deleting an active row records the supplied timestamp and returns `true`.
/// - Deleting an already deleted row changes nothing and returns `false`.
/// - Restoring a deleted row clears the timestamp and returns `true`.
/// - Restoring an active row changes nothing and returns `false`.
///
/// The timestamp is a string because the core does not choose a date library.
/// An adapter usually stores an RFC 3339 value or a database timestamp.
pub trait SoftDelete {
    /// Return the deletion timestamp, or `None` when the row is active.
    fn deleted_at(&self) -> Option<&str>;

    /// Replace the deletion timestamp.
    ///
    /// An adapter maps this to its deleted-at column. `None` restores the row.
    fn set_deleted_at(&mut self, deleted_at: Option<String>);

    /// Whether the row carries a deletion timestamp.
    fn is_deleted(&self) -> bool {
        self.deleted_at().is_some()
    }

    /// Whether the row has no deletion timestamp.
    fn is_active(&self) -> bool {
        self.deleted_at().is_none()
    }

    /// Mark the row deleted if it is active.
    ///
    /// Returns `true` when the row changed. A second delete is a no-op and
    /// keeps the first timestamp, so a retry cannot move a row's deletion
    /// time or erase a restore audit trail.
    fn soft_delete(&mut self, at: &str) -> bool {
        if self.is_deleted() {
            return false;
        }
        self.set_deleted_at(Some(at.to_owned()));
        true
    }

    /// Clear the deletion timestamp if the row is deleted.
    ///
    /// Returns `true` when the row changed. Restoring an active row is a
    /// no-op.
    fn restore(&mut self) -> bool {
        if self.is_deleted() {
            self.set_deleted_at(None);
            true
        } else {
            false
        }
    }
}

/// Which rows a query should include.
///
/// The default is [`Scope::Active`], because a normal application query must
/// not return deleted rows by accident. A caller that needs deleted rows asks
/// for [`Scope::WithDeleted`] or [`Scope::OnlyDeleted`] explicitly.
///
/// ```
/// use iron_soft_delete::Scope;
///
/// assert_eq!(Scope::default(), Scope::Active);
/// assert!(Scope::WithDeleted.includes(Some("2026-12-13T12:00:00Z")));
/// assert!(!Scope::Active.includes(Some("2026-12-13T12:00:00Z")));
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Scope {
    /// Only rows without a deletion timestamp.
    #[default]
    Active,
    /// Active and deleted rows.
    WithDeleted,
    /// Only rows with a deletion timestamp.
    OnlyDeleted,
}

impl Scope {
    /// Whether a timestamp is visible through this scope.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_soft_delete::Scope;
    ///
    /// assert!(Scope::Active.includes(None));
    /// assert!(!Scope::Active.includes(Some("deleted")));
    /// assert!(Scope::WithDeleted.includes(Some("deleted")));
    /// assert!(Scope::OnlyDeleted.includes(Some("deleted")));
    /// assert!(!Scope::OnlyDeleted.includes(None));
    /// ```
    #[must_use]
    pub fn includes(self, deleted_at: Option<&str>) -> bool {
        match self {
            Scope::Active => deleted_at.is_none(),
            Scope::WithDeleted => true,
            Scope::OnlyDeleted => deleted_at.is_some(),
        }
    }

    /// Whether a model is visible through this scope.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_soft_delete::{Scope, SoftDelete};
    ///
    /// struct Row(Option<String>);
    ///
    /// impl SoftDelete for Row {
    ///     fn deleted_at(&self) -> Option<&str> {
    ///         self.0.as_deref()
    ///     }
    ///
    ///     fn set_deleted_at(&mut self, deleted_at: Option<String>) {
    ///         self.0 = deleted_at;
    ///     }
    /// }
    ///
    /// assert!(Scope::Active.permits(&Row(None)));
    /// assert!(!Scope::OnlyDeleted.permits(&Row(None)));
    /// ```
    #[must_use]
    pub fn permits<T: SoftDelete + ?Sized>(self, item: &T) -> bool {
        self.includes(item.deleted_at())
    }
}

/// Keep the rows that the scope includes, in their original order.
///
/// The function takes ownership of the rows. It does not sort, deduplicate or
/// change any row. An empty input returns an empty vector.
///
/// # Examples
///
/// ```
/// use iron_soft_delete::{filter, Scope, SoftDelete};
///
/// #[derive(Clone)]
/// struct Row {
///     name: &'static str,
///     deleted_at: Option<String>,
/// }
///
/// impl SoftDelete for Row {
///     fn deleted_at(&self) -> Option<&str> {
///         self.deleted_at.as_deref()
///     }
///
///     fn set_deleted_at(&mut self, deleted_at: Option<String>) {
///         self.deleted_at = deleted_at;
///     }
/// }
///
/// let rows = vec![
///     Row { name: "a", deleted_at: None },
///     Row { name: "b", deleted_at: Some("2026-12-13".into()) },
///     Row { name: "c", deleted_at: None },
/// ];
///
/// let active = filter(rows, Scope::Active);
/// assert_eq!(active.iter().map(|row| row.name).collect::<Vec<_>>(), ["a", "c"]);
/// ```
#[must_use]
pub fn filter<T, I>(items: I, scope: Scope) -> Vec<T>
where
    T: SoftDelete,
    I: IntoIterator<Item = T>,
{
    items
        .into_iter()
        .filter(|item| scope.permits(item))
        .collect()
}

/// Keep references to the rows that the scope includes, in their order.
///
/// This is the borrowing form of [`filter`]. It is useful when the caller
/// still owns the collection. An empty input returns an empty vector.
///
/// # Examples
///
/// ```
/// use iron_soft_delete::{filter_ref, Scope, SoftDelete};
///
/// #[derive(Default)]
/// struct Row(Option<String>);
///
/// impl SoftDelete for Row {
///     fn deleted_at(&self) -> Option<&str> {
///         self.0.as_deref()
///     }
///
///     fn set_deleted_at(&mut self, deleted_at: Option<String>) {
///         self.0 = deleted_at;
///     }
/// }
///
/// let rows = vec![Row(None), Row(Some("deleted".into()))];
/// let active = filter_ref(&rows, Scope::Active);
/// assert_eq!(active.len(), 1);
/// assert!(active[0].is_active());
/// ```
#[must_use]
pub fn filter_ref<'a, T, I>(items: I, scope: Scope) -> Vec<&'a T>
where
    T: SoftDelete + ?Sized + 'a,
    I: IntoIterator<Item = &'a T>,
{
    items
        .into_iter()
        .filter(|item| scope.permits(*item))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{filter, filter_ref, Scope, SoftDelete};

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Row {
        id: u32,
        deleted_at: Option<String>,
    }

    impl Row {
        fn active(id: u32) -> Row {
            Row {
                id,
                deleted_at: None,
            }
        }

        fn deleted(id: u32, at: &str) -> Row {
            Row {
                id,
                deleted_at: Some(at.to_owned()),
            }
        }
    }

    impl SoftDelete for Row {
        fn deleted_at(&self) -> Option<&str> {
            self.deleted_at.as_deref()
        }

        fn set_deleted_at(&mut self, deleted_at: Option<String>) {
            self.deleted_at = deleted_at;
        }
    }

    fn ids(rows: &[Row]) -> Vec<u32> {
        rows.iter().map(|row| row.id).collect()
    }

    #[test]
    fn a_new_row_is_active() {
        let row = Row::active(1);
        assert!(row.is_active());
        assert!(!row.is_deleted());
        assert_eq!(row.deleted_at(), None);
    }

    #[test]
    fn soft_delete_records_the_timestamp() {
        let mut row = Row::active(1);
        assert!(row.soft_delete("2026-12-13T12:00:00Z"));
        assert!(row.is_deleted());
        assert_eq!(row.deleted_at(), Some("2026-12-13T12:00:00Z"));
    }

    #[test]
    fn a_second_delete_is_a_no_op() {
        let mut row = Row::active(1);
        assert!(row.soft_delete("first"));
        assert!(!row.soft_delete("second"));
        assert_eq!(row.deleted_at(), Some("first"));
    }

    #[test]
    fn restore_clears_the_timestamp() {
        let mut row = Row::deleted(1, "2026-12-13");
        assert!(row.restore());
        assert!(row.is_active());
        assert_eq!(row.deleted_at(), None);
    }

    #[test]
    fn restoring_an_active_row_is_a_no_op() {
        let mut row = Row::active(1);
        assert!(!row.restore());
        assert!(row.is_active());
    }

    #[test]
    fn scopes_include_the_right_timestamps() {
        assert!(Scope::Active.includes(None));
        assert!(!Scope::Active.includes(Some("deleted")));
        assert!(Scope::WithDeleted.includes(None));
        assert!(Scope::WithDeleted.includes(Some("deleted")));
        assert!(!Scope::OnlyDeleted.includes(None));
        assert!(Scope::OnlyDeleted.includes(Some("deleted")));
    }

    #[test]
    fn scopes_apply_to_models() {
        assert!(Scope::Active.permits(&Row::active(1)));
        assert!(!Scope::Active.permits(&Row::deleted(1, "deleted")));
        assert!(Scope::WithDeleted.permits(&Row::deleted(1, "deleted")));
        assert!(Scope::OnlyDeleted.permits(&Row::deleted(1, "deleted")));
        assert!(!Scope::OnlyDeleted.permits(&Row::active(1)));
    }

    #[test]
    fn active_filter_keeps_order() {
        let rows = vec![
            Row::active(1),
            Row::deleted(2, "deleted"),
            Row::active(3),
            Row::deleted(4, "deleted"),
            Row::active(5),
        ];
        assert_eq!(ids(&filter(rows, Scope::Active)), [1, 3, 5]);
    }

    #[test]
    fn with_deleted_filter_keeps_every_row_in_order() {
        let rows = vec![Row::active(1), Row::deleted(2, "deleted"), Row::active(3)];
        assert_eq!(ids(&filter(rows, Scope::WithDeleted)), [1, 2, 3]);
    }

    #[test]
    fn only_deleted_filter_keeps_order() {
        let rows = vec![
            Row::deleted(1, "deleted"),
            Row::active(2),
            Row::deleted(3, "deleted"),
        ];
        assert_eq!(ids(&filter(rows, Scope::OnlyDeleted)), [1, 3]);
    }

    #[test]
    fn an_empty_collection_stays_empty() {
        let rows: Vec<Row> = Vec::new();
        assert!(filter(rows, Scope::WithDeleted).is_empty());
    }

    #[test]
    fn borrowed_filter_keeps_order_and_ownership() {
        let rows = vec![Row::active(1), Row::deleted(2, "deleted"), Row::active(3)];
        let active = filter_ref(&rows, Scope::Active);
        assert_eq!(active.iter().map(|row| row.id).collect::<Vec<_>>(), [1, 3]);
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn filter_accepts_an_iterator() {
        let rows = [Row::active(1), Row::deleted(2, "deleted")];
        let active = filter(rows.iter().cloned(), Scope::OnlyDeleted);
        assert_eq!(ids(&active), [2]);
    }
}
