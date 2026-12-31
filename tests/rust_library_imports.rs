use roundhouse::{emit::rust, runtime_src::parse_library_with_rbs};
use std::process::Command;

#[path = "support/scratch.rs"]
mod scratch;

#[test]
fn preserve_an_imported_type_and_nullable_reads_in_a_generic_class() {
    let source = br##"
class Shelf
  def initialize(source)
    @source = source
    @count = nil
  end
  def set_count(n); @count = n; nil; end
  def label; "count=#{@count}"; end
  def copy(items); items.dup; end
  def at(items, i); items[i]; end
end
"##;
    let imports = "class Source[T]\n  def read: () -> Array[T]\nend\n";
    let rbs = r##"
class Shelf[T]
  @count: Integer?
  def initialize: (Source[T] source) -> void
  def set_count: (Integer n) -> void
  def label: () -> String
  def copy: (Array[T] items) -> Array[T]
  def at: (Array[T] items, Integer i) -> T?
end
"##;
    let emit = |imports: &str| {
        let classes = parse_library_with_rbs(source, &format!("{imports}{rbs}"), "shelf.rb").unwrap();
        rust::emit_library_classes_with_imports(&classes, imports).unwrap()
    };
    let mut rs = emit(imports);
    assert!(!rs.contains("struct Source"));
    assert!(rs.contains("pub source: Source<T>"));
    // Every declaration must produce the same Rust we compile and run below.
    for declaration in [
        "class Source[T]\nend\n",
        "class Source[T < Base]\nend\n",
        "class Source[T]\n  def size: () -> Integer\nend\n",
        "class Source[T]\n  @value: T\nend\n",
        "class Source[T]\n  def self.size: () -> Integer\nend\n",
        "class Source[T]\nend\nclass Source\nend\n",
        "class Source\nend\nclass Source[T]\nend\n",
        "class Source[T]\nend\nclass Source[T]\nend\n",
    ] {
        assert_eq!(emit(declaration), rs, "{declaration}");
    }
    rs.push_str(
        r#"
#[derive(Clone,Default)]
pub struct Source<T>(Vec<T>);
fn main(){
    let mut shelf = Shelf::new(Source(vec![String::from("a")]));
    assert_eq!(shelf.label(),"count=");
    shelf.set_count(4);
    assert_eq!(shelf.label(),"count=4");
    let items = shelf.copy(shelf.source.0.clone());
    assert_eq!(shelf.at(items.clone(), -1).as_deref(),Some("a"));
    assert_eq!(shelf.at(items.clone(),1),None);
    assert_eq!(shelf.at(items,i64::MIN),None);
    assert_eq!(shelf.at(vec![],0),None);
}
"#,
    );
    compile_and_run("generic-import", &rs);
}

#[test]
fn nullable_array_copies_preserve_nil_and_respect_narrowing() {
    let source = br#"
class Copies
  def self.copy(items); items.clone; end
  def self.duplicate(items); items.dup; end
  def self.guarded(items); return [0] if items.nil?; items.clone; end
  def self.branched(items); if items.nil?; [0]; else; items.dup; end; end
end
"#;
    let rbs = r#"
class Copies
  def self.copy: (Array[Integer]? items) -> Array[Integer]?
  def self.duplicate: (Array[Integer]? items) -> Array[Integer]?
  def self.guarded: (Array[Integer]? items) -> Array[Integer]
  def self.branched: (Array[Integer]? items) -> Array[Integer]
end
"#;
    let classes = parse_library_with_rbs(source, rbs, "copies.rb").unwrap();
    let mut rs = rust::emit_library_classes(&classes).unwrap();
    rs.push_str(
        r#"
fn main() {
    for copy in [Copies::copy, Copies::duplicate] {
        assert_eq!(copy(None), None);
        assert_eq!(copy(Some(vec![])), Some(vec![]));
        assert_eq!(copy(Some(vec![4])), Some(vec![4]));
    }
    for copy in [Copies::guarded, Copies::branched] {
        assert_eq!(copy(None), vec![0]);
        assert_eq!(copy(Some(vec![4])), vec![4]);
    }
}
"#,
    );
    compile_and_run("nullable-array-copies", &rs);
}

fn compile_and_run(name: &str, rs: &str) {
    let dir = scratch::dir(name);
    std::fs::write(dir.join("main.rs"), rs).unwrap();
    let output = Command::new("rustc")
        .current_dir(&dir)
        .args(["--edition=2024", "main.rs", "-o", "run"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{rs}\n{}", String::from_utf8_lossy(&output.stderr));
    assert!(Command::new(dir.join("run")).status().unwrap().success());
}

#[test]
fn imported_classes_must_have_unambiguous_rust_names_and_arities() {
    let source = b"class Shelf\n  def initialize(item); @item = item; end\nend";
    let rbs = "class Shelf[T]\n  def initialize: (T item) -> void\nend\n";
    let classes = parse_library_with_rbs(source, rbs, "shelf.rb").unwrap();
    let emit = |imports: &str| rust::emit_library_classes_with_imports(&classes, imports);
    assert_eq!(emit(rbs).unwrap(), rust::emit_library_classes(&classes).unwrap());

    let generic = "class Source[T]\nend\n";
    for nested in ["class Source\nend\n", generic] {
        let legacy = format!("module Legacy\n{nested}end\n");
        for imports in [format!("{generic}{legacy}"), format!("{legacy}{generic}")] {
            assert_eq!(emit(&imports).unwrap_err(), "ambiguous generic import Source", "{imports}");
        }
    }
    for imports in ["class Legacy::Shelf\nend\n", "class Legacy::Shelf[T]\nend\n"] {
        assert_eq!(emit(imports).unwrap_err(), "ambiguous generic import Shelf", "{imports}");
    }
    assert_eq!(emit("class Shelf\nend\n").unwrap(), emit(rbs).unwrap());
    assert_eq!(emit("class Shelf[K, V]\nend\n").unwrap_err(), "conflicting generic arities for Shelf");
    let plain_rbs = "class Shelf\n  def initialize: (Integer item) -> void\nend\n";
    let plain = parse_library_with_rbs(source, plain_rbs, "shelf.rb").unwrap();
    assert_eq!(
        rust::emit_library_classes_with_imports(&plain, rbs).unwrap_err(),
        "conflicting generic arities for Shelf"
    );
    assert_eq!(
        rust::emit_library_classes_with_imports(&plain, "class Legacy::Shelf[T]\nend\n").unwrap_err(),
        "ambiguous generic import Shelf"
    );
    let conflict = format!("{generic}class Source[K, V]\nend\n");
    assert_eq!(emit(&conflict).unwrap_err(), "conflicting generic arities for Source");
}

#[test]
fn unsupported_external_parameters_are_not_plain_imports() {
    let source = b"class Shelf\n  def initialize(source); @source = source; end\nend";
    let rbs = "class Shelf[T]\n  def initialize: (Source[T] source) -> void\nend\n";
    for params in ["out T", "in T", "T = String", "T < Array[String]"] {
        let imports = format!("class Source[{params}]\nend\n");
        let classes = parse_library_with_rbs(source, &format!("{imports}{rbs}"), "shelf.rb").unwrap();
        assert_eq!(
            rust::emit_library_classes_with_imports(&classes, &imports).unwrap_err(),
            "unsupported type parameters for generic import Source",
            "{imports}"
        );
    }

    let unsupported = "class Store::Source[out T]\nend\n";
    let reopened = "class Store::Source[T]\nend\n";
    for imports in [format!("{unsupported}{reopened}"), format!("{reopened}{unsupported}")] {
        assert_eq!(
            rust::emit_library_classes_with_imports(&[], &imports).unwrap_err(),
            "unsupported type parameters for generic import Store::Source",
            "{imports}"
        );
    }
}

#[test]
fn repeating_an_erased_local_class_in_the_contract_keeps_it_erased() {
    let source = b"class Wrapper\n  def initialize(item); @item = item; end\nend";
    let rbs = "class Wrapper[out T]\n  def initialize: (T item) -> void\nend\n";
    let classes = parse_library_with_rbs(source, rbs, "wrapper.rb").unwrap();
    let local = rust::emit_library_classes(&classes).unwrap();
    assert!(local.contains("pub struct Wrapper {"), "{local}");
    assert_eq!(rust::emit_library_classes_with_imports(&classes, rbs).unwrap(), local);
}
