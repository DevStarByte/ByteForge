use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use super::css::{self, Media, Rgba, Sheet};
use super::dom::{self, Display, Kind, Len, Options, Unit};
use super::*;

const COUNTER: &str = r#"@page "/counter"
@using Microsoft.AspNetCore.Components
@inject NavigationManager Nav

<PageTitle>Counter</PageTitle>

<h1>Counter</h1>

@* a comment *@
<p role="status">Current count: @currentCount</p>

<button class="btn btn-primary" @onclick="IncrementCount">Click me</button>
<a href="mailto:me@example.com">me@example.com</a> @@home

@code {
    private int currentCount = 0;
    [Parameter] public string Title { get; set; } = "Hello; there";

    private void IncrementCount()
    {
        currentCount++;
        var local = 5;
    }
}
"#;

fn elements(nodes: &[Node]) -> Vec<&Element> {
    nodes.iter().filter_map(|n| if let Node::Element(e) = n { Some(e) } else { None }).collect()
}

#[test]
fn directives_markup_and_code() {
    let page = parse(COUNTER);
    assert_eq!(page.route.as_deref(), Some("/counter"));
    let els = elements(&page.nodes);
    let tags: Vec<&str> = els.iter().map(|e| e.tag.as_str()).collect();
    assert_eq!(tags, ["PageTitle", "h1", "p", "button", "a"]);
    assert_eq!(els[2].children[1], Node::Expr { code: "currentCount".into(), at: COUNTER.find("@currentCount").unwrap() });
    assert_eq!(els[3].attrs[1].name, "@onclick");
    assert_eq!(els[1].at, COUNTER.find("<h1>").unwrap());
    // E-mail addresses and @@ are text.
    assert_eq!(els[4].children, vec![Node::Text("me@example.com".into())]);
    assert!(page.nodes.iter().any(|n| matches!(n, Node::Text(t) if t.contains("@home"))));
    assert_eq!(page.fields.get("currentCount").map(String::as_str), Some("0"));
    assert_eq!(page.fields.get("Title").map(String::as_str), Some("Hello; there"));
    // Method-local assignments aren't fields.
    assert!(!page.fields.contains_key("local"));
}

#[test]
fn control_blocks() {
    let src = r#"@if (forecasts == null)
{
    <p><em>Loading...</em></p>
}
else
{
    <table class="table">
        <tbody>
        @foreach (var f in forecasts)
        {
            <tr><td>@f.Date.ToShortDateString()</td><td>@(f.TemperatureC * 9 / 5)</td></tr>
        }
        </tbody>
    </table>
}
@{ var greeting = "Hi"; }
<p>@greeting, you</p>
@switch (x) { case 1: <b>one</b> break; default: <i>other</i> break; }
"#;
    let page = parse(src);
    let blocks: Vec<&str> = page.nodes.iter().filter_map(|n| if let Node::Block { label, .. } = n { Some(label.as_str()) } else { None }).collect();
    assert_eq!(blocks, ["if (forecasts == null)", "else", "switch (x)"]);
    let Node::Block { children, .. } = &page.nodes.iter().find(|n| matches!(n, Node::Block { label, .. } if label == "else")).unwrap() else { unreachable!() };
    let table = elements(children)[0];
    let tbody = elements(&table.children)[0];
    let Node::Block { label, children: rows, .. } = tbody.children.iter().find(|n| matches!(n, Node::Block { .. })).unwrap() else { unreachable!() };
    assert_eq!(label, "foreach (var f in forecasts)");
    let tr = elements(rows)[0];
    let tds = elements(&tr.children);
    assert_eq!(tds[0].children[0], Node::Expr { code: "f.Date.ToShortDateString()".into(), at: src.find("@f.Date").unwrap() });
    assert!(matches!(&tds[1].children[0], Node::Expr { code, .. } if code == "f.TemperatureC * 9 / 5"));
    assert_eq!(page.fields.get("greeting").map(String::as_str), Some("Hi"));
    let Node::Block { children: cases, .. } = page.nodes.iter().find(|n| matches!(n, Node::Block { label, .. } if label.starts_with("switch"))).unwrap() else { unreachable!() };
    assert_eq!(elements(cases).iter().map(|e| e.tag.as_str()).collect::<Vec<_>>(), ["b", "i"]);
}

#[test]
fn attributes_with_expressions() {
    let page = parse(r#"<div class="card @(active ? "on" : "off") x-@kind" style="width: 10px" disabled data-x='a'>@("lit")</div><input @bind="name" />"#);
    let els = elements(&page.nodes);
    let class = &els[0].attrs[0];
    assert_eq!(
        class.value,
        Some(vec![Part::Text("card ".into()), Part::Expr(r#"active ? "on" : "off""#.into()), Part::Text(" x-".into()), Part::Expr("kind".into())])
    );
    assert_eq!(els[0].attrs[2], Attr { name: "disabled".into(), value: None });
    assert_eq!(els[0].attrs[3].value, Some(vec![Part::Text("a".into())]));
    assert_eq!(els[1].attrs[0].name, "@bind");
}

#[test]
fn unclosed_and_stray_tags_recover() {
    let page = parse("<div><p>one<p>two</div><span>after</span></b>");
    let els = elements(&page.nodes);
    assert_eq!(els.iter().map(|e| e.tag.as_str()).collect::<Vec<_>>(), ["div", "span"]);
}

#[test]
fn css_selectors_media_and_values() {
    let sheet = Sheet::parse(
        "/* c */ .a > .b + p:first-child, #x { color: red !important; margin: 0 auto }\n@media (min-width: 768px) { .wide { display: flex } }\n@media print { .p { color: red } }\n.q:hover { color: blue }",
        Media { width: 1024.0, dark: false },
    );
    assert_eq!(sheet.rules.len(), 4);
    assert_eq!(sheet.rules[0].selector.specificity, (0, 3, 1));
    assert!(sheet.rules[0].decls[0].important);
    assert!(Sheet::parse("@media (min-width: 768px) { .wide { display: flex } }", Media { width: 500.0, dark: false }).rules.is_empty());
    assert_eq!(css::length_px("calc(-.5 * 1.5rem)", 16.0, 16.0, 1000.0), Some(-12.0));
    assert_eq!(css::length_px("2em", 10.0, 16.0, 1000.0), Some(20.0));
    assert_eq!(css::parse_color("#0d6efd", Rgba::TRANSPARENT), Some(Rgba::rgb(13, 110, 253)));
    assert_eq!(css::parse_color("rgba(13, 110, 253, .5)", Rgba::TRANSPARENT), Some(Rgba { r: 13, g: 110, b: 253, a: 0.5 }));
    assert_eq!(css::parse_color("rgb(0 0 0 / 50%)", Rgba::TRANSPARENT), Some(Rgba { r: 0, g: 0, b: 0, a: 0.5 }));
    let vars = HashMap::from([("--a".to_owned(), "1px".to_owned())]);
    assert_eq!(css::substitute_vars("var(--a) solid var(--b, red)", &vars).as_deref(), Some("1px solid red"));
    assert_eq!(css::substitute_vars("var(--missing)", &vars), None);
}

fn unit(name: &str, src: &str, css: Option<&str>) -> Rc<Unit> {
    Rc::new(Unit { path: PathBuf::from(format!("/app/{name}.razor")), page: parse(src), scoped_css: css.map(str::to_owned) })
}

const BOOTSTRAPISH: &str = r#"
:root { --bs-primary: #0d6efd; --bs-body-font-size: 1rem }
body { margin: 0; font-size: var(--bs-body-font-size); color: #212529 }
.btn { --bs-btn-padding-x: .75rem; --bs-btn-bg: transparent; padding: .375rem var(--bs-btn-padding-x); background-color: var(--bs-btn-bg); border: 1px solid transparent; border-radius: .375rem }
.btn-primary { --bs-btn-bg: var(--bs-primary); color: #fff }
.row { display: flex; flex-wrap: wrap; margin-left: calc(-.5 * 1.5rem) }
.row > * { padding-left: calc(1.5rem * .5) }
@media (min-width: 768px) { .col-md-6 { flex: 0 0 auto; width: 50% } }
"#;

#[test]
fn document_with_components_layout_and_styles() {
    let page = unit(
        "Index",
        r#"@page "/"
<PageTitle>Home @Name</PageTitle>
<div class="row"><div class="col-md-6"><button class="btn btn-primary">Save</button></div></div>
<Greeting Name="Ada" Count="@count"><em>child</em></Greeting>
<SurveyPrompt Title="x" /><ToastProvider />
<p style="color: rgb(1, 2, 3); margin: 4px 8px">@count items, @unknown</p>
@code { int count = 3; string Name = "Page"; }
"#,
        Some("p { font-weight: bold } .greet { color: red }"),
    );
    let greeting = unit("Greeting", "<div class=\"greet\">Hello @Name (@Count) @ChildContent</div>", Some(".greet { font-style: italic }"));
    let layout = unit("MainLayout", "<nav>Menu</nav><main>@Body</main>", None);
    let components: HashMap<String, Rc<Unit>> = HashMap::from([("Greeting".into(), greeting), ("MainLayout".into(), layout)]);
    let sheets = vec![Rc::new(Sheet::parse(BOOTSTRAPISH, Media { width: 1024.0, dark: false }))];

    let doc = dom::build(&page, &components, &sheets, Options { width: 1024.0, layout: false });
    assert_eq!(doc.title.as_deref(), Some("Home Page"));
    assert_eq!(doc.layout.as_deref(), Some("MainLayout"));
    assert_eq!(doc.unknown, ["SurveyPrompt"]);
    assert!(doc.find("nav").is_none(), "no layout unless asked");

    let button = doc.find("button").unwrap();
    let s = &doc.nodes[button].style;
    assert_eq!(s.background, Some(Rgba::rgb(13, 110, 253)), "the variable chain resolved");
    assert_eq!(s.color, Rgba::rgb(255, 255, 255));
    assert_eq!((s.padding[0], s.padding[1]), (6.0, 12.0));
    assert_eq!(s.radius, 6.0);
    assert_eq!(s.border[0], 1.0);
    let row = doc.nodes.iter().position(|n| n.attr("class") == Some("row")).unwrap();
    assert_eq!(doc.nodes[row].style.display, Display::Flex);
    assert_eq!(doc.nodes[row].style.margin[3], Len::Px(-12.0));
    let col = doc.nodes.iter().position(|n| n.attr("class") == Some("col-md-6")).unwrap();
    assert_eq!(doc.nodes[col].style.width, Len::Pct(0.5));
    assert_eq!(doc.nodes[col].style.padding[3], 12.0);

    // The component got its parameters and child content, and its own scoped style.
    let greet = doc.nodes.iter().position(|n| n.attr("class") == Some("greet")).unwrap();
    assert_eq!(doc.text(greet), "Hello Ada (3) child");
    assert!(doc.nodes[greet].style.italic);
    assert_eq!(doc.nodes[greet].style.color, Rgba::rgb(0x21, 0x25, 0x29), "the page's scoped .greet doesn't reach into the component");
    let p = doc.nodes.iter().position(|n| n.tag() == Some("p")).unwrap();
    assert_eq!(doc.text(p), "3 items, @unknown");
    assert!(doc.nodes[p].children.iter().any(|&c| doc.nodes[c].kind == Kind::Expr("unknown".into())));
    assert_eq!(doc.nodes[p].style.color, Rgba::rgb(1, 2, 3));
    assert_eq!(doc.nodes[p].style.weight, 700);
    assert_eq!(doc.nodes[p].style.margin, [Len::Px(4.0), Len::Px(8.0), Len::Px(4.0), Len::Px(8.0)]);

    // Narrow: the md column no longer gets half the width.
    let narrow = vec![Rc::new(Sheet::parse(BOOTSTRAPISH, Media { width: 400.0, dark: false }))];
    let doc = dom::build(&page, &components, &narrow, Options { width: 400.0, layout: true });
    let col = doc.nodes.iter().position(|n| n.attr("class") == Some("col-md-6")).unwrap();
    assert_eq!(doc.nodes[col].style.width, Len::Auto);
    // With the layout: the page sits in its <main>.
    let main = doc.find("main").unwrap();
    assert!(doc.find("nav").is_some());
    assert!(doc.text(main).contains("Save"));
    assert_eq!(doc.files.len(), 3);
}

#[test]
fn builtin_components_become_html() {
    let page = unit(
        "Form",
        r#"<EditForm Model="model"><InputText class="form-control" @bind-Value="name" /><InputCheckbox @bind-Value="agree" /><NavLink href="counter" Match="NavLinkMatch.All">Counter</NavLink><ValidationSummary /></EditForm>
<AuthorizeView><Authorized>Hi</Authorized><NotAuthorized>Log in</NotAuthorized></AuthorizeView>
@code { string name = "Ada"; bool agree = true; }"#,
        None,
    );
    let doc = dom::build(&page, &HashMap::<String, Rc<Unit>>::new(), &[], Options { width: 1000.0, layout: true });
    let inputs: Vec<&dom::DNode> = doc.nodes.iter().filter(|n| n.tag() == Some("input")).collect();
    assert_eq!(inputs[0].attr("value"), Some("Ada"));
    assert_eq!(inputs[0].attr("type"), Some("text"));
    assert_eq!(inputs[1].attr("checked"), Some(""));
    let a = doc.find("a").unwrap();
    assert_eq!(doc.nodes[a].attr("href"), Some("counter"));
    assert!(doc.find("form").is_some());
    let labels: Vec<&str> = doc.nodes.iter().filter_map(|n| if let Kind::Block(l) = &n.kind { Some(l.as_str()) } else { None }).collect();
    assert_eq!(labels, ["Authorized", "NotAuthorized"]);
    assert!(doc.unknown.is_empty(), "{:?}", doc.unknown);
}

#[test]
fn values_of_expressions() {
    let env = HashMap::from([("name".to_owned(), "Ada".to_owned()), ("n".to_owned(), "2".to_owned())]);
    assert_eq!(dom::value_of("name", &env).as_deref(), Some("Ada"));
    assert_eq!(dom::value_of("this.name", &env).as_deref(), Some("Ada"));
    assert_eq!(dom::value_of(r#"$"Hi {name}, {n:N0} {{x}}""#, &env).as_deref(), Some("Hi Ada, 2 {x}"));
    assert_eq!(dom::value_of(r#"missing ?? "none""#, &env).as_deref(), Some("none"));
    assert_eq!(dom::value_of("nameof(Model.Title)", &env).as_deref(), Some("Title"));
    assert_eq!(dom::value_of("Foo()", &env), None);
}

