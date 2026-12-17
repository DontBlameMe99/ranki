use ranki_model::StockModelKind;
use ranki_model::Store;
use serde_json::Value;
use serde_json::json;

use crate::CliResult;
use crate::commands::StoreContext;
use crate::output::OutputFormat;
use crate::output::write_json;
use crate::output::write_stdout;

pub fn model_json(id: &str, model: &ranki_model::NoteModel) -> Value {
    json!({
        "id": id,
        "name": model.name,
        "fields": model.fields,
        "templates": model.templates.iter().map(|template| &template.name).collect::<Vec<_>>()
    })
}

pub fn print_models(ctx: &StoreContext<'_>) -> CliResult<()> {
    let models = ctx.collection.models()?;
    let mut rows = Vec::new();
    for model in &models {
        if matches!(ctx.output, OutputFormat::Json) {
            rows.push(model_json(&model.id.to_string(), model));
        } else {
            print_model_line(&model.id.to_string(), model)?;
        }
    }
    let installed_names: Vec<String> = models
        .iter()
        .map(|model| model.name.to_ascii_lowercase())
        .collect();
    let installed_kinds: Vec<StockModelKind> =
        models.iter().filter_map(StockModelKind::of).collect();
    for kind in StockModelKind::ALL {
        let name = kind.name();
        if installed_names
            .iter()
            .any(|installed| installed == &name.to_ascii_lowercase())
            || installed_kinds.contains(&kind)
        {
            continue;
        }
        let model = kind.definition();
        if matches!(ctx.output, OutputFormat::Json) {
            rows.push(model_json("stock", &model));
        } else {
            print_model_line("stock", &model)?;
        }
    }
    if matches!(ctx.output, OutputFormat::Json) {
        return write_json(&json!({"models": rows}));
    }
    Ok(())
}

fn print_model_line(id: &str, model: &ranki_model::NoteModel) -> CliResult<()> {
    let mut line = format!(
        "{id}\t{}\t{}\t{}",
        model.name,
        model.fields.len(),
        model.templates.len()
    );
    for field in &model.fields {
        line.push('\t');
        line.push_str(field);
    }
    for template in &model.templates {
        line.push('\t');
        line.push_str(&template.name);
    }
    line.push('\n');
    write_stdout(&line)
}
