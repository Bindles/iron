//! The fields an admin shows and edits.

use iron_orm::FieldMeta;

/// The control a field uses in the form.
///
/// The widget is chosen from the model's column type and can be overridden on
/// the [`Field`]. It says nothing about how a value is stored: the adapter
/// still coerces through the column type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Widget {
    /// A single-line text input.
    Text,
    /// A multi-line `<textarea>`.
    Textarea,
    /// A checkbox; an absent checkbox is `false`.
    Checkbox,
    /// A number input.
    Number,
    /// A `datetime-local` input.
    Datetime,
}

/// One field in an admin resource.
///
/// ```
/// use iron_admin::Field;
///
/// let title = Field::new("title").searchable().sortable();
/// assert_eq!(title.name(), "title");
/// assert!(title.is_searchable());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub(crate) name: &'static str,
    pub(crate) label: Option<&'static str>,
    pub(crate) widget: Widget,
    pub(crate) read_only: bool,
    pub(crate) hidden: bool,
    pub(crate) searchable: bool,
    pub(crate) sortable: bool,
}

impl Field {
    /// A text field.
    pub fn new(name: &'static str) -> Field {
        Field::with_widget(name, Widget::Text)
    }

    /// A text field, named for symmetry with [`Field::textarea`].
    pub fn text(name: &'static str) -> Field {
        Field::with_widget(name, Widget::Text)
    }

    /// A multi-line text field.
    pub fn textarea(name: &'static str) -> Field {
        Field::with_widget(name, Widget::Textarea)
    }

    /// A checkbox.
    pub fn boolean(name: &'static str) -> Field {
        Field::with_widget(name, Widget::Checkbox)
    }

    /// A number input.
    pub fn number(name: &'static str) -> Field {
        Field::with_widget(name, Widget::Number)
    }

    /// A `datetime-local` input.
    pub fn datetime(name: &'static str) -> Field {
        Field::with_widget(name, Widget::Datetime)
    }

    fn with_widget(name: &'static str, widget: Widget) -> Field {
        Field {
            name,
            label: None,
            widget,
            read_only: false,
            hidden: false,
            searchable: false,
            sortable: false,
        }
    }

    /// Use `label` in the table header and the form instead of the humanized
    /// field name.
    pub fn label(mut self, label: &'static str) -> Field {
        self.label = Some(label);
        self
    }

    /// Show this field in the index and the show page, and leave it out of the
    /// form.
    ///
    /// `id`, `created_at` and `updated_at` are read-only by default.
    pub fn read_only(mut self) -> Field {
        self.read_only = true;
        self
    }

    /// Leave this field out of the index, the show page and the form.
    pub fn hidden(mut self) -> Field {
        self.hidden = true;
        self
    }

    /// Include this field in the index's search box.
    pub fn searchable(mut self) -> Field {
        self.searchable = true;
        self
    }

    /// Allow the index to sort on this field.
    pub fn sortable(mut self) -> Field {
        self.sortable = true;
        self
    }

    /// The column name.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The widget the form uses.
    pub fn widget(&self) -> Widget {
        self.widget
    }

    /// The label, humanized from the name unless one was set.
    pub fn label_text(&self) -> String {
        match self.label {
            Some(label) => label.to_string(),
            None => iron_foundation::inflect::humanize(self.name),
        }
    }

    /// Whether the field is absent from the form.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Whether the field is absent from every page.
    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// Whether the index searches this field.
    pub fn is_searchable(&self) -> bool {
        self.searchable
    }

    /// Whether the index can sort on this field.
    pub fn is_sortable(&self) -> bool {
        self.sortable
    }
}

/// A [`Field`] paired with the model column it came from.
///
/// [`resolve_fields`](crate::resolve_fields) builds these from `M::FIELDS` and
/// the resource's overrides. The render functions read the column type from
/// `meta` and the presentation from `field`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedField {
    /// The compile-time column metadata from the model.
    pub meta: FieldMeta,
    /// The admin's presentation of that column.
    pub field: Field,
}
