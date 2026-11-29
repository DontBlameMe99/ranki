//! Browse-specific glyphs copied from the reference mockup.

use rune::Icon;

pub static SEARCH: Icon = Icon {
    name: "browse-icon-search",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></g>"#,
};

pub static CHEVRON_RIGHT: Icon = Icon {
    name: "browse-icon-chevron-right",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m9 6 6 6-6 6"/></g>"#,
};

pub static CHEVRON_DOWN: Icon = Icon {
    name: "browse-icon-chevron-down",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></g>"#,
};

pub static BOOK: Icon = Icon {
    name: "browse-icon-book",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M5 4h12a2 2 0 0 1 2 2v14H7a2 2 0 0 1-2-2zM5 18a2 2 0 0 1 2-2h12"/></g>"#,
};

pub static LAYERS: Icon = Icon {
    name: "browse-icon-layers",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m12 3 9 5-9 5-9-5zM3 13l9 5 9-5"/></g>"#,
};

pub static MORE: Icon = Icon {
    name: "browse-icon-more",
    view: 24.0,
    body: r#"<g fill="currentColor" stroke="none"><circle cx="5" cy="12" r="1.7"/><circle cx="12" cy="12" r="1.7"/><circle cx="19" cy="12" r="1.7"/></g>"#,
};
