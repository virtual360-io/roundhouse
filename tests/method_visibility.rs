//! Local, statically known visibility survives lexical flattening and Ruby
//! family emission. This does not claim strict-target dispatch equivalence.

use std::collections::HashMap;
use std::path::PathBuf;

use roundhouse::dialect::{MethodDef, MethodReceiver, MethodVisibility, ModelBodyItem};
use roundhouse::ingest::{
    ingest_app_from_tree, ingest_controller, ingest_library_class, ingest_library_classes,
    ingest_model, ingest_schema,
};
use roundhouse::schema::Schema;

fn methods(source: &str, model: bool) -> Vec<MethodDef> {
    if model {
        ingest_model(
            source.as_bytes(),
            "thing.rb",
            &Schema::default(),
            &Default::default(),
        )
        .expect("model ingest")
        .expect("model")
        .body
        .into_iter()
        .filter_map(|item| match item {
            ModelBodyItem::Method { method, .. } => Some(method),
            _ => None,
        })
        .collect()
    } else {
        ingest_library_class(source.as_bytes(), "thing.rb")
            .expect("library ingest")
            .expect("class")
            .into_methods()
    }
}

fn visibility<'a>(methods: impl IntoIterator<Item = &'a MethodDef>, name: &str, receiver: MethodReceiver) -> MethodVisibility {
    methods
        .into_iter()
        .filter(|m| m.name.as_str() == name && m.receiver == receiver)
        .last()
        .expect(name)
        .visibility
}

#[test]
fn a_reopened_data_factory_accepts_local_visibility_markers() {
    for block in [
        "private\n  def hidden = digest.to_s\n  public\n  def label = hidden",
        "def hidden = digest.to_s\n  private :hidden\n  def label = hidden",
        "private def hidden = digest.to_s\n  def label = hidden",
    ] {
        let source = format!("Artifact = Data.define(:digest) do\n  {block}\n  def self.build(value) = new(value)\n  private_class_method :build\n  def self.make(value) = build(value)\nend\nclass Artifact\n  def extra = label\nend\n");
        let classes = ingest_library_classes(source.as_bytes(), "artifact.rb").expect("safe Data reopening");
        let record = classes.iter().find(|c| c.name.0.as_str() == "Artifact").unwrap();
        assert_eq!(classes.iter().filter(|c| c.name == record.name).count(), 1);
        for (name, receiver, want) in [
            ("hidden", MethodReceiver::Instance, MethodVisibility::Private),
            ("label", MethodReceiver::Instance, MethodVisibility::Public),
            ("extra", MethodReceiver::Instance, MethodVisibility::Public),
            ("build", MethodReceiver::Class, MethodVisibility::Private),
            ("make", MethodReceiver::Class, MethodVisibility::Public),
        ] {
            assert_eq!(visibility(record.methods(), name, receiver), want, "{source}: {name}");
        }
    }
}

#[test]
fn instance_and_singleton_defaults_are_lexical_not_sticky() {
    use MethodReceiver::{Class, Instance};
    use MethodVisibility::{Private, Protected, Public};
    let source = r#"class Thing < ApplicationRecord
  private
  def hidden; 11; end
  def self.visible; 12; end
  class << self
    def first; 13; end
    protected
    def guarded; 14; end
    private
    def hidden; 15; end
  end
  def still_hidden; 16; end
  class << self
    def fresh; 17; end
    private :first
  end
  public
  def later; 18; end
  def initialize; @value = 19; end
end"#;
    for model in [false, true] {
        let methods = methods(source, model);
        for (name, receiver, want) in [
            ("hidden", Instance, Private),
            ("visible", Class, Public),
            ("first", Class, Private),
            ("guarded", Class, Protected),
            ("hidden", Class, Private),
            ("still_hidden", Instance, Private),
            ("fresh", Class, Public),
            ("later", Instance, Public),
            ("initialize", Instance, Private),
        ] {
            assert_eq!(
                visibility(&methods, name, receiver),
                want,
                "model={model} {name}"
            );
        }
    }
}

#[test]
fn repeated_private_hooks_keep_duplicate_evidence_but_named_changes_still_error() {
    for name in ["initialize", "initialize_copy", "initialize_dup", "initialize_clone"] {
        let source = format!("class Thing\n  def {name}; 11; end\n  def {name}; 29; end\nend");
        let definitions = methods(&source, false);
        assert_eq!(definitions.len(), 2, "duplicate evidence lost: {name}");
        assert!(definitions.iter().all(|m| m.visibility == MethodVisibility::Private));

        let changed = source.replace(
            &format!("  def {name}; 29; end"),
            &format!("  public :{name}\n  def {name}; 29; end"),
        );
        assert!(ingest_library_class(changed.as_bytes(), "thing.rb").is_err(), "{changed}");
    }
}

#[test]
fn named_and_inline_changes_do_not_change_the_next_definition() {
    use MethodReceiver::{Class, Instance};
    use MethodVisibility::{Private, Protected, Public};
    let source = r#"class Thing < ApplicationRecord
  def helper; 21; end
  private :helper
  def later; 22; end
  protected def guarded; 23; end
  def last; 24; end
  def self.hidden; 25; end
  private_class_method :hidden
  private_class_method def self.inline_hidden; 26; end
  def self.visible; 27; end
  public_class_method :hidden
  public :helper
end"#;
    for model in [false, true] {
        let methods = methods(source, model);
        for (name, receiver, want) in [
            ("helper", Instance, Public),
            ("later", Instance, Public),
            ("guarded", Instance, Protected),
            ("last", Instance, Public),
            ("hidden", Class, Public),
            ("inline_hidden", Class, Private),
            ("visible", Class, Public),
        ] {
            assert_eq!(
                visibility(&methods, name, receiver),
                want,
                "model={model} {name}"
            );
        }
    }
}

#[test]
fn private_class_method_follows_module_function() {
    for source in [
        "module BulkWrite\n  module_function\n  def build_row\n    1\n  end\n  private_class_method :build_row\nend\n",
        "module BulkWrite\n  def build_row\n    1\n  end\n  module_function :build_row\n  private_class_method :build_row\nend\n",
        "module BulkWrite\n  module_function\n  def build_row\n    1\n  end\n  def other\n    2\n  end\n  private_class_method :build_row, :other\nend\n",
    ] {
        let classes = ingest_library_classes(source.as_bytes(), "thing.rb").expect(source);
        let methods = classes[0].methods();
        assert_eq!(
            visibility(methods.clone(), "build_row", MethodReceiver::Class),
            MethodVisibility::Private,
            "{source}"
        );
        if source.contains("def other") {
            assert_eq!(
                visibility(methods, "other", MethodReceiver::Class),
                MethodVisibility::Private,
                "{source}"
            );
        }
    }
    let restored = "module BulkWrite\n  module_function\n  def build_row\n    1\n  end\n  private_class_method :build_row\n  public_class_method :build_row\nend\n";
    let restored = ingest_library_classes(restored.as_bytes(), "thing.rb").expect("public_class_method");
    assert_eq!(
        visibility(restored[0].methods(), "build_row", MethodReceiver::Class),
        MethodVisibility::Public
    );
    let undefined = "module BulkWrite\n  module_function\n  def build_row\n    1\n  end\n  private_class_method :missing\nend\n";
    assert!(
        ingest_library_classes(undefined.as_bytes(), "thing.rb").is_err(),
        "a name module_function never copied stays an error"
    );
}

#[test]
fn public_ends_module_function_copy_tracking() {
    let source = "module BulkWrite\n  module_function\n  def build_row\n    1\n  end\n  public\n  def later\n    2\n  end\n  private_class_method :later\nend\n";
    assert!(
        ingest_library_classes(source.as_bytes(), "thing.rb").is_err(),
        "public ends module_function, so later is not a class method"
    );
}

#[test]
fn private_class_method_accepts_several_defined_class_methods() {
    let source = "class Probe\n  def self.a; 1; end\n  def self.b; 2; end\n  def self.c; 3; end\n  private_class_method :a, :b, :c\n  public_class_method :b\nend\n";
    let methods = methods(source, false);
    assert_eq!(visibility(&methods, "a", MethodReceiver::Class), MethodVisibility::Private);
    assert_eq!(visibility(&methods, "b", MethodReceiver::Class), MethodVisibility::Public);
    assert_eq!(visibility(&methods, "c", MethodReceiver::Class), MethodVisibility::Private);
}

#[test]
fn a_modifier_if_is_not_a_conditional_visibility_declaration() {
    // `return value if value.is_a?(Kind)` is one expression. A visibility
    // marker inside `if` / `unless` / `else` is still dynamic.
    for (body, accepted) in [
        ("def parse(value)\n    return value if value.is_a?(String)\n    value\n  end", true),
        ("def parse(value)\n    return value unless value.nil?\n    value\n  end", true),
        ("def self.helper; 1; end\n  private_class_method :helper", true),
        ("def self.helper; 1; end\n  private_class_method :helper, :other", false),
        ("def parse(value)\n    if value\n      private :parse\n    end\n    value\n  end", true),
        ("def parse(value)\n    unless value\n      private :parse\n    else\n      value\n    end\n  end", true),
        ("if ready\n    private\n    def hidden; 1; end\n  end", false),
        // A plain accessor in a load-time conditional's branch is carried
        // with its branch (`ConditionalDefinitions`); a class-level one
        // is not.
        ("def present; 1; end\n  if enabled\n    attr_reader :token\n  end", true),
        ("def present; 1; end\n  unless enabled\n    attr_writer :token\n  else\n    attr_accessor :other\n  end", true),
        ("def present; 1; end\n  if enabled\n    cattr_reader :domain\n  end", false),
        ("def present; 1; end\n  mattr_accessor :label", true),
        ("return value if value", true),
        ("unless ready\n    def hidden; 1; end\n  else\n    private :helper\n  end\n  def helper; 1; end", false),
        ("def self.helper; 1; end\n  class << self\n    private_class_method :helper\n  end", false),
    ] {
        let source = format!("module Toolkit\n  {body}\nend");
        let result = ingest_library_classes(source.as_bytes(), "toolkit.rb");
        if result.is_ok() != accepted {
            panic!("body={body}\nresult={result:?}");
        }
        if accepted && body.contains("mattr_accessor :label") {
            let classes = result.expect("bare accessor");
            assert!(
                classes[0].methods().any(|m| m.name.as_str() == "label"),
                "a bare accessor is kept; {body}"
            );
        } else if accepted && body.contains("private_class_method :helper") && !body.contains(",") {
            let classes = result.expect("private_class_method");
            let methods = classes
                .iter()
                .find(|c| c.methods().any(|m| m.name.as_str() == "helper"))
                .expect("helper class")
                .methods();
            assert_eq!(
                visibility(methods, "helper", MethodReceiver::Class),
                MethodVisibility::Private,
                "{body}"
            );
        }
    }
}

/// A model carries a marker naming a method its body does not define
/// (generated, a superclass's or a gem's) for the lowering and the
/// analyzer; a library class carries it as a body statement, which the
/// Ruby family writes back (Hashie's `private :_regular_reader` after
/// `alias _regular_reader []`) and the other targets report as dropped.
#[test]
fn an_inherited_visibility_change_is_carried_by_a_model() {
    for body in ["private :inherited", "private_class_method :inherited"] {
        let source = format!("class Thing < ApplicationRecord\n{body}\nend");
        let model = ingest_model(source.as_bytes(), "thing.rb", &Schema::default(), &Default::default())
            .unwrap_or_else(|e| panic!("model refused {body}: {e:?}"))
            .expect("a model");
        assert!(
            model.body.iter().any(|item| matches!(item,
                roundhouse::dialect::ModelBodyItem::Unknown { expr, .. }
                    if expr.decisions & roundhouse::expr::INHERITED_VISIBILITY != 0)),
            "{body}"
        );
        let class = ingest_library_class(source.as_bytes(), "thing.rb").unwrap_or_else(|e| panic!("library refused {body}: {e:?}"));
        assert!(
            class.iter().any(|lc| lc.calls().any(|call| matches!(&*call.node,
                roundhouse::expr::ExprNode::Send { method, .. } if method.as_str() == body.split(' ').next().unwrap()))),
            "library dropped {body}"
        );
    }
    let nested = "class Thing < ApplicationRecord\nclass << self\n  private :inherited\nend\nend";
    assert!(
        ingest_model(nested.as_bytes(), "thing.rb", &Schema::default(), &Default::default()).is_err(),
        "a marker in `class << self` has no statement to carry it"
    );
}

#[test]
fn forward_inherited_dynamic_and_ambiguous_changes_stay_errors() {
    for body in [
        "private :later\n def later; 1; end",
        "private_class_method :later\n def self.later; 1; end",
        "def same; 1; end\n def same; 2; end\n private :same",
        "def same; 1; end\n private :same\n def same; 2; end",
        "private\n def same; 1; end\n public\n def same; 2; end",
        "def self.only; 1; end\n private :only",
        "def only; 1; end\n private_class_method :only",
        "def helper; 1; end\n private name",
        "def self.helper; 1; end\n private def self.other; 2; end",
        "def helper; 1; end\n private :helper if condition",
        "if condition\n def helper; 1; end\n end\n private :helper",
        "def helper; 1; end\n class << self; private :helper; end",
    ] {
        let source = format!("class Thing < ApplicationRecord\n{body}\nend");
        assert!(
            ingest_model(
                source.as_bytes(),
                "thing.rb",
                &Schema::default(),
                &Default::default()
            )
            .is_err(),
            "model accepted {body}"
        );
        assert!(
            ingest_library_class(source.as_bytes(), "thing.rb").is_err(),
            "library accepted {body}"
        );
    }
}

#[test]
fn ordinary_method_bodies_are_not_outer_visibility_declarations() {
    let source = "class Thing < ApplicationRecord\n def macro; private :generated; end\n def later; 1; end\nend";
    for model in [false, true] {
        let methods = methods(source, model);
        assert_eq!(
            visibility(&methods, "later", MethodReceiver::Instance),
            MethodVisibility::Public
        );
    }
}

#[test]
fn a_concern_carrier_is_not_the_modules_own_singleton_scope() {
    for carrier in ["class_methods do", "module ClassMethods"] {
        let source = format!(
            "module Helpers\n def self.helper; 1; end\n {carrier}\n private :helper\n end\nend"
        );
        assert!(
            ingest_library_classes(source.as_bytes(), "helpers.rb").is_err(),
            "{source}"
        );
        let source = format!(
            "module Helpers\n {carrier}\n def helper; 1; end\n end\n private_class_method :helper\nend"
        );
        assert!(
            ingest_library_classes(source.as_bytes(), "helpers.rb").is_err(),
            "{source}"
        );
    }
}

#[test]
fn second_singleton_level_inside_carriers_remains_unsupported() {
    for carrier in [
        "class << self",
        "class_methods do",
        "module ClassMethods",
        "def self.included(base); class << base",
    ] {
        let end = if carrier.starts_with("def") { "end; end" } else { "end" };
        for declaration in [
            "def helper; 1; end; private_class_method :helper",
            "private_class_method def helper; 1; end",
            "def helper; 1; end; public_class_method :helper",
            "public_class_method def helper; 1; end",
            "private; module_function; def helper; 1; end",
            "private; def helper; 1; end; module_function :helper",
        ] {
            let source = format!(
                "class Thing < ApplicationRecord\n{carrier}\n{declaration}\n{end}\nend"
            );
            let error = ingest_library_class(source.as_bytes(), "thing.rb").unwrap_err();
            assert!(error.to_string().contains("nested singleton"), "{source}: {error}");
            let error = ingest_model(
                source.as_bytes(),
                "thing.rb",
                &Schema::default(),
                &Default::default(),
            ).unwrap_err();
            assert!(error.to_string().contains("nested singleton"), "{source}: {error}");
        }
    }
}

#[test]
fn nested_classes_and_modules_have_independent_defaults_and_names() {
    let source = r#"class Thing < ApplicationRecord
  private
  def same; 1; end
  class Child
    def same; 2; end
    protected def guarded; 3; end
  end
  module Helpers
    def same; 4; end
  end
end"#;
    let classes = ingest_library_classes(source.as_bytes(), "thing.rb").unwrap();
    let child = classes
        .iter()
        .find(|c| c.name.0.as_str() == "Thing::Child")
        .unwrap()
        .methods();
    let helpers = classes
        .iter()
        .find(|c| c.name.0.as_str() == "Thing::Helpers")
        .unwrap()
        .methods();
    assert_eq!(
        visibility(child.clone(), "same", MethodReceiver::Instance),
        MethodVisibility::Public
    );
    assert_eq!(
        visibility(child, "guarded", MethodReceiver::Instance),
        MethodVisibility::Protected
    );
    assert_eq!(
        visibility(helpers, "same", MethodReceiver::Instance),
        MethodVisibility::Public
    );
    for model in [false, true] {
        assert_eq!(
            visibility(&methods(source, model), "same", MethodReceiver::Instance),
            MethodVisibility::Private
        );
    }
}

/// A private `attr_reader` in a model is a reader method carrying that
/// visibility (mission_control-jobs' `RecurringTask#queue_adapter`); a
/// private writer or accessor is still refused, since mass assignment
/// refuses its key in Rails and the model lowering does not model that.
#[test]
fn nonpublic_model_readers_are_private_methods_and_writers_are_refused() {
    for body in ["private\n attr_reader :value", "attr_reader :value\n private :value"] {
        let source = format!("class Thing < ApplicationRecord\n{body}\nend");
        assert_eq!(visibility(&methods(&source, true), "value", MethodReceiver::Instance), MethodVisibility::Private, "{source}");
    }
    let both = methods("class Thing < ApplicationRecord\n attr_reader :value, :shown\n private :value\nend", true);
    assert_eq!(visibility(&both, "value", MethodReceiver::Instance), MethodVisibility::Private);
    assert_eq!(visibility(&both, "shown", MethodReceiver::Instance), MethodVisibility::Public);
    for body in ["private\n attr_writer :value", "attr_accessor :value\n private :value"] {
        let source = format!("class Thing < ApplicationRecord\n{body}\nend");
        assert!(
            ingest_model(source.as_bytes(), "thing.rb", &Schema::default(), &Default::default()).is_err(),
            "{source}"
        );
    }
    // Over a column, Rails' private reader reads an ivar the record never sets.
    let schema = ingest_schema(b"ActiveRecord::Schema[8.1].define(version: 1) do\n  create_table :things do |t|\n    t.string :value\n  end\nend\n", "db/schema.rb").unwrap();
    let source = "class Thing < ApplicationRecord\n private\n attr_reader :value\nend";
    assert!(ingest_model(source.as_bytes(), "thing.rb", &schema, &Default::default()).is_err());
    let source = "class Thing < ApplicationRecord\n attribute :secret, :string\n private\n attr_reader :secret\nend";
    assert!(ingest_model(source.as_bytes(), "thing.rb", &Schema::default(), &Default::default()).is_err());
}

/// A model aliases a private def under `private` with `alias_method`. The
/// alias is a copy of the def with the original's visibility, as Ruby gives it:
/// `T.private_instance_methods(false)` is `[:hidden, :hidden_too]`, the
/// public ones `[:shown, :shown_too]`.
#[test]
fn a_model_alias_method_of_a_local_def_copies_it_with_the_originals_visibility() {
    let source = "class Thing < ApplicationRecord\n def shown; 1; end\n private\n def hidden; 2; end\n alias_method :hidden_too, :hidden\n alias_method :shown_too, :shown\nend";
    let methods = methods(source, true);
    for (name, want) in [
        ("hidden", MethodVisibility::Private),
        ("hidden_too", MethodVisibility::Private),
        ("shown", MethodVisibility::Public),
        ("shown_too", MethodVisibility::Public),
    ] {
        assert_eq!(visibility(&methods, name, MethodReceiver::Instance), want, "{name}");
    }
    let copy = methods.iter().find(|m| m.name.as_str() == "hidden_too").unwrap();
    let original = methods.iter().find(|m| m.name.as_str() == "hidden").unwrap();
    assert_eq!(copy.body, original.body);
}

/// Ruby's alias of a def that calls `super` reaches the original name's
/// super method; a renamed copy would reach its own, so it is not made.
#[test]
fn a_model_alias_method_of_a_super_calling_def_is_not_copied() {
    let source = "class Thing < ApplicationRecord\n private\n def save; super; end\n alias_method :store, :save\nend";
    assert!(
        ingest_model(source.as_bytes(), "thing.rb", &Schema::default(), &Default::default()).is_err(),
        "{source}"
    );
}

#[test]
fn a_custom_definition_can_unambiguously_override_an_accessor() {
    let source =
        "class Thing < ApplicationRecord\n attr_reader :value\n private\n def value; 7; end\nend";
    for model in [false, true] {
        assert_eq!(
            visibility(&methods(source, model), "value", MethodReceiver::Instance),
            MethodVisibility::Private
        );
    }
}

#[test]
fn accessors_and_aliases_capture_visibility_at_their_own_position() {
    let source = r#"class Thing
  attr_reader :value
  alias_method :early, :value
  private :value
  alias_method :late, :value
  protected
  attr_accessor :guarded
  public
  attr_reader :later
end"#;
    let methods = methods(source, false);
    for (name, want) in [
        ("value", MethodVisibility::Private),
        ("early", MethodVisibility::Public),
        ("late", MethodVisibility::Private),
        ("guarded", MethodVisibility::Protected),
        ("guarded=", MethodVisibility::Protected),
        ("later", MethodVisibility::Public),
    ] {
        assert_eq!(visibility(&methods, name, MethodReceiver::Instance), want);
    }
}

#[test]
fn serde_defaults_old_ir_to_public_and_round_trips_each_visibility() {
    let mut method = methods("class Thing; def helper; 1; end; end", false).remove(0);
    let mut old = serde_json::to_value(&method).unwrap();
    old.as_object_mut().unwrap().remove("visibility");
    let decoded: MethodDef = serde_json::from_value(old).unwrap();
    assert_eq!(decoded.visibility, MethodVisibility::Public);
    for visibility in [
        MethodVisibility::Public,
        MethodVisibility::Protected,
        MethodVisibility::Private,
    ] {
        method.visibility = visibility;
        assert_eq!(
            serde_json::from_str::<MethodDef>(&serde_json::to_string(&method).unwrap()).unwrap(),
            method
        );
    }
}

#[test]
fn concerns_keep_method_visibility_through_splicing_and_lowering() {
    for carrier in ["class_methods do", "module ClassMethods"] {
        let concern = format!(
            r#"module Helpers
  extend ActiveSupport::Concern
  private
  def instance_helper; 31; end
  {carrier}
    def class_wrapper; class_helper; end
    private def class_helper; 32; end
    protected
    def guarded; 33; end
  end
end"#
        );
        let tree: HashMap<PathBuf, Vec<u8>> = [
            ("db/schema.rb", "ActiveRecord::Schema.define do; create_table :things do |t|; t.string :name; end; end"),
            ("app/models/thing.rb", "class Thing < ApplicationRecord; include Helpers; def later; 34; end; end"),
            ("app/models/concerns/helpers.rb", concern.as_str()),
        ].into_iter().map(|(p, c)| (PathBuf::from(p), c.as_bytes().to_vec())).collect();
        let mut app = ingest_app_from_tree(tree).expect("ingest app");
        let model = &app.models[0];
        let methods: Vec<_> = model
            .body
            .iter()
            .filter_map(|i| match i {
                ModelBodyItem::Method { method, .. } => Some(method.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            visibility(&methods, "class_helper", MethodReceiver::Class),
            MethodVisibility::Private
        );
        assert_eq!(
            visibility(&methods, "class_wrapper", MethodReceiver::Class),
            MethodVisibility::Public
        );
        roundhouse::session::analyze_and_lower(&mut app);
        let output = roundhouse::emit::ruby::emit_lowered_models(&app);
        let model = &output
            .iter()
            .find(|f| f.path.ends_with("thing.rb"))
            .unwrap()
            .content;
        assert!(
            model.contains("end\n  private_class_method :class_helper"),
            "{model}"
        );
        assert!(model.contains("protected :guarded"), "{model}");
        assert!(model.contains("def later"), "{model}");
        assert!(!model.contains("\n  private\n"), "{model}");
        let libs = ingest_library_classes(concern.as_bytes(), "helpers.rb").unwrap();
        assert!(
            libs[0]
                
                .calls()
                .all(|c| !roundhouse::emit::ruby::emit_expr(c).starts_with("private"))
        );
    }
}

/// A concern's `ClassMethods` carrier written with `class << self; def
/// extended(base)` hooks that singleton is the carrier module's own, not the
/// includers' class side the carrier is flattened into, so the refusal says so.
#[test]
fn a_class_methods_carrier_singleton_is_refused_by_name() {
    let source = "module Sharded\n  extend ActiveSupport::Concern\n\n  module ClassMethods\n    class << self\n      def extended(base)\n        base\n      end\n    end\n\n    def sharded?\n      true\n    end\n  end\nend\n";
    let error = ingest_library_classes(source.as_bytes(), "sharded.rb").unwrap_err();
    assert!(
        error.to_string().contains(
            "`class << self` in a concern's `ClassMethods` defines the carrier module's own singleton methods"
        ),
        "{error}"
    );
}

#[test]
fn a_def_on_the_class_s_own_name_is_a_class_method() {
    for source in [
        "class Shape\n  def Shape.configure(x)\n    x\n  end\nend\n",
        "module Graph\n  class Shape\n    def Shape.configure(x)\n      x\n    end\n  end\nend\n",
    ] {
        let classes = ingest_library_classes(source.as_bytes(), "shape.rb").expect(source);
        let shape = classes.iter().find(|c| c.name.0.as_str().ends_with("Shape")).expect(source);
        assert_eq!(visibility(shape.methods(), "configure", MethodReceiver::Class), MethodVisibility::Public, "{source}");
    }
    let foreign = "class Shape\n  def Other.configure(x)\n    x\n  end\nend\n";
    assert!(ingest_library_classes(foreign.as_bytes(), "shape.rb").is_err(), "a def on another class stays refused");
}

#[test]
fn inline_visibility_attr_accessors_preserve_lexical_defaults_and_overrides() {
    use MethodReceiver::{Class, Instance};
    use MethodVisibility::{Private, Protected, Public};

    // Edge case 1: `private attr_reader :a; def b; end` leaves `b` public.
    let m = methods("class Box\n  private attr_reader :a\n  def b; 1; end\nend\n", false);
    assert_eq!(visibility(&m, "a", Instance), Private);
    assert_eq!(visibility(&m, "b", Instance), Public);

    // Edge case 2: `private; public attr_reader :a; def b; end` leaves `b` private.
    let m = methods("class Box\n  private\n  public attr_reader :a\n  def b; 1; end\nend\n", false);
    assert_eq!(visibility(&m, "a", Instance), Public);
    assert_eq!(visibility(&m, "b", Instance), Private);

    // Edge case 3: 0-arg inline wrapper is a clean no-op in both library classes and models.
    for body in [
        "private attr_reader\n  def b; 1; end",
        "protected attr_writer\n  def b; 1; end",
        "public attr_accessor\n  def b; 1; end",
    ] {
        let lib_src = format!("class Box\n  {body}\nend\n");
        let m = methods(&lib_src, false);
        assert_eq!(m.len(), 1, "{lib_src}");
        assert_eq!(visibility(&m, "b", Instance), Public, "{lib_src}");

        let model_src = format!("class Thing < ApplicationRecord\n  {body}\nend\n");
        let model = ingest_model(model_src.as_bytes(), "thing.rb", &Schema::default(), &Default::default())
            .expect("model ingest")
            .expect("model");
        assert!(
            !model.body.iter().any(|i| matches!(i, ModelBodyItem::Unknown { .. })),
            "0-arg inline accessor must not leave Unknown item: {model_src}"
        );
        let mm = methods(&model_src, true);
        assert_eq!(visibility(&mm, "b", Instance), Public, "{model_src}");
    }

    // Edge case 4: multi-arg `private attr_accessor :a, :b` and subsequent `public :a`.
    let m = methods("class Box\n  private attr_accessor :a, :b\nend\n", false);
    for name in ["a", "a=", "b", "b="] {
        assert_eq!(visibility(&m, name, Instance), Private, "{name}");
    }
    let m = methods("class Box\n  private attr_accessor :a\n  public :a\nend\n", false);
    assert_eq!(visibility(&m, "a", Instance), Public);
    assert_eq!(visibility(&m, "a=", Instance), Private);

    // Edge case 5: `private attr_reader :a; def a; 42; end` overrides under lexical default (public).
    let m = methods("class Box\n  private attr_reader :a\n  def a; 42; end\nend\n", false);
    assert_eq!(visibility(&m, "a", Instance), Public);

    // Edge case 6: `private attr_reader :a; private :a; def a; 42; end` is refused as ambiguous.
    let err = ingest_library_class(
        b"class Box\n  private attr_reader :a\n  private :a\n  def a; 42; end\nend\n",
        "box.rb",
    )
    .unwrap_err();
    assert!(err.to_string().contains("ambiguous visibility"), "{err}");

    // Edge case 8: `class << self` in library class/module.
    let m = methods(
        "class Box\n  class << self\n    private attr_reader :a\n    protected attr_writer :w\n    def b; 1; end\n  end\nend\n",
        false,
    );
    assert_eq!(visibility(&m, "a", Class), Private);
    assert_eq!(visibility(&m, "w=", Class), Protected);
    assert_eq!(visibility(&m, "b", Class), Public);

    // Edge case 20: idiomatic `ApplicationQuery` + subclass shape using
    // forwarding endless methods, default `self.class.model.all`, and
    // `private attr_reader :relation`.
    let query_src = r#"class ApplicationQuery
  class << self
    def resolve(...) = new.resolve(...)
    def model = name.deconstantize.constantize
  end

  def initialize(relation = self.class.model.all)
    @relation = relation
  end

  private attr_reader :relation
end

class RecentArticlesQuery < ApplicationQuery
  def resolve(limit = 10)
    relation.limit(limit)
  end
end
"#;
    let query_classes =
        ingest_library_classes(query_src.as_bytes(), "application_query.rb").expect("ApplicationQuery ingest");
    let base_query = query_classes
        .iter()
        .find(|c| c.name.0.as_str() == "ApplicationQuery")
        .expect("ApplicationQuery");
    assert_eq!(visibility(base_query.methods(), "resolve", Class), Public);
    assert_eq!(visibility(base_query.methods(), "model", Class), Public);
    assert_eq!(visibility(base_query.methods(), "initialize", Instance), Private);
    assert_eq!(visibility(base_query.methods(), "relation", Instance), Private);
    let sub_query = query_classes
        .iter()
        .find(|c| c.name.0.as_str() == "RecentArticlesQuery")
        .expect("RecentArticlesQuery");
    assert_eq!(visibility(sub_query.methods(), "resolve", Instance), Public);
}

#[test]
fn inline_visibility_attr_accessors_in_modules_concerns_structs_conditionals_and_models() {
    use MethodReceiver::{Class, Instance};
    use MethodVisibility::{Private, Protected, Public};

    // Edge case 10: module whose ONLY declaration is `private attr_reader :x`, and `class_methods`.
    let only_mod = ingest_library_classes(
        b"module OnlyPrivateAttr\n  private attr_reader :x\nend\n",
        "only.rb",
    )
    .expect("module surfaced");
    assert_eq!(only_mod.len(), 1);
    assert_eq!(visibility(only_mod[0].methods(), "x", Instance), Private);

    let concern = ingest_library_classes(
        b"module ConcernMod\n  extend ActiveSupport::Concern\n  class_methods do\n    private attr_reader :x\n    def y; x; end\n  end\nend\n",
        "concern.rb",
    )
    .expect("concern surfaced");
    assert_eq!(concern.len(), 1);
    assert_eq!(visibility(concern[0].methods(), "x", Class), Private);
    assert_eq!(visibility(concern[0].methods(), "y", Class), Public);

    // Edge case 11 (positive): `module_function` mode stays active past `private attr_reader :x`,
    // `mfp1` (`private def a = 1; module_function :a`), and `smb1` (bare 0-arg `self.module_function`).
    let mf = ingest_library_classes(
        b"module ModFn\n  module_function\n  private attr_reader :x\n  def y; 1; end\nend\n",
        "mod_fn.rb",
    )
    .expect("module_function + inline attr_reader");
    assert_eq!(visibility(mf[0].methods(), "x", Instance), Private);
    assert_eq!(visibility(mf[0].methods(), "y", Class), Public);
    assert_eq!(visibility(mf[0].methods(), "y", Instance), Private);

    let mfp1 = ingest_library_classes(
        b"module Mfp1\n  private def a = 1\n  module_function :a\nend\n",
        "mfp1.rb",
    )
    .expect("mfp1 must stay supported");
    assert_eq!(visibility(mfp1[0].methods(), "a", Class), Public);
    assert_eq!(visibility(mfp1[0].methods(), "a", Instance), Private);

    let smb1 = ingest_library_classes(
        b"module Smb1\n  self.module_function\n  def a = 1\nend\n",
        "smb1.rb",
    )
    .expect("smb1 bare 0-arg self.module_function must stay supported");
    assert_eq!(visibility(smb1[0].methods(), "a", Class), Public);
    assert_eq!(visibility(smb1[0].methods(), "a", Instance), Private);

    // Bare 0-arg `module_function {}` and `self.module_function {}` ignore their
    // block in Ruby and keep enabling `module_function` mode.
    for bare_block_src in [
        "module BareMfBlock\n  module_function {}\n  def a = 1\nend\n",
        "module SelfBareMfBlock\n  self.module_function {}\n  def a = 1\nend\n",
    ] {
        let classes = ingest_library_classes(bare_block_src.as_bytes(), "bare_mf_block.rb")
            .expect(bare_block_src);
        assert_eq!(visibility(classes[0].methods(), "a", Class), Public, "{bare_block_src}");
        assert_eq!(visibility(classes[0].methods(), "a", Instance), Private, "{bare_block_src}");
    }

    // Edge case 12: `extend self; private attr_reader :x` keeps Private on both copies.
    let ext = ingest_library_classes(
        b"module ExtSelf\n  extend self\n  private attr_reader :x\nend\n",
        "ext.rb",
    )
    .expect("extend self + private attr_reader");
    assert_eq!(visibility(ext[0].methods(), "x", Class), Private);

    // Edge case 13: Concern `included do` with `private attr_reader :x` on library vs model includers.
    let concern_src = "module HiddenAttr\n  extend ActiveSupport::Concern\n  included do\n    private attr_reader :x\n    def y; x; end\n  end\nend\n";
    let lib_tree: HashMap<PathBuf, Vec<u8>> = [
        ("db/schema.rb", "ActiveRecord::Schema.define do; end"),
        ("app/models/concerns/hidden_attr.rb", concern_src),
        ("app/services/holder.rb", "class Holder\n  include HiddenAttr\n  def initialize(x); @x = x; end\nend\n"),
    ]
    .into_iter()
    .map(|(p, c)| (PathBuf::from(p), c.as_bytes().to_vec()))
    .collect();
    let (app, lib_ingest_diags) =
        roundhouse::ingest::prism::scope(|| ingest_app_from_tree(lib_tree));
    let mut app = app.expect("library includer ingests cleanly");
    let mut lib_diags = lib_ingest_diags;
    lib_diags.extend(roundhouse::session::analyze_and_lower(&mut app));
    lib_diags.extend(roundhouse::analyze::diagnose(&app));
    assert!(
        !lib_diags.iter().any(|d| d.severity == roundhouse::diagnostic::Severity::Error),
        "library includer must have zero errors: {lib_diags:?}"
    );
    let holder = app.library_classes.iter().find(|c| c.name.0.as_str() == "Holder").expect("Holder");
    assert_eq!(visibility(holder.methods(), "x", Instance), Private);
    let hidden_attr = app.library_classes.iter().find(|c| c.name.0.as_str() == "HiddenAttr").expect("HiddenAttr");
    assert_eq!(visibility(hidden_attr.methods(), "y", Instance), Public);

    // Concern `included do` with `private attr_reader :x` followed by `def x; 1; end` (hidden accessor)
    // and with `alias to_s x` (alias hoist).
    let alias_concern_src = "module AliasedHidden\n  extend ActiveSupport::Concern\n  included do\n    private attr_reader :x\n    alias to_s x\n  end\nend\n";
    let alias_classes = ingest_library_classes(alias_concern_src.as_bytes(), "aliased.rb").expect("alias hoist");
    assert_eq!(visibility(alias_classes[0].methods(), "x", Instance), Private);
    assert_eq!(visibility(alias_classes[0].methods(), "to_s", Instance), Private);

    let hidden_override_tree: HashMap<PathBuf, Vec<u8>> = [
        ("db/schema.rb", "ActiveRecord::Schema.define do; end"),
        ("app/models/concerns/overridden.rb", "module Overridden\n  extend ActiveSupport::Concern\n  included do\n    private attr_reader :x\n    def x; 99; end\n  end\nend\n"),
        ("app/services/holder.rb", "class Holder\n  include Overridden\nend\n"),
    ]
    .into_iter()
    .map(|(p, c)| (PathBuf::from(p), c.as_bytes().to_vec()))
    .collect();
    let (hidden_app, mut diags) =
        roundhouse::ingest::prism::scope(|| ingest_app_from_tree(hidden_override_tree));
    let mut hidden_app = hidden_app.expect("hidden override ingest");
    diags.extend(roundhouse::session::analyze_and_lower(&mut hidden_app));
    diags.extend(roundhouse::analyze::diagnose(&hidden_app));
    assert!(
        !diags.iter().any(|d| d.severity == roundhouse::diagnostic::Severity::Error),
        "unexpected errors: {diags:?}"
    );

    // Model includer of `included do; private attr_reader :x; end` stays honestly refused.
    let model_tree: HashMap<PathBuf, Vec<u8>> = [
        ("db/schema.rb", "ActiveRecord::Schema.define do; create_table :things do |t|; t.string :name; end; end"),
        ("app/models/application_record.rb", "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\nend\n"),
        ("app/models/concerns/hidden_attr.rb", concern_src),
        ("app/models/thing.rb", "class Thing < ApplicationRecord\n  include HiddenAttr\nend\n"),
    ]
    .into_iter()
    .map(|(p, c)| (PathBuf::from(p), c.as_bytes().to_vec()))
    .collect();
    let (model_app, mut model_diags) =
        roundhouse::ingest::prism::scope(|| ingest_app_from_tree(model_tree));
    let mut model_app = model_app.expect("tree");
    model_diags.extend(roundhouse::session::analyze_and_lower(&mut model_app));
    model_diags.extend(roundhouse::analyze::diagnose(&model_app));
    assert!(
        model_diags.iter().any(|d| d.severity == roundhouse::diagnostic::Severity::Error
            && d.message.contains("included do")),
        "model includer must refuse private attr_reader inside included do: {model_diags:?}"
    );

    // Edge case 14: ActiveRecord model positive & negative cases.
    let model_ok = methods(
        "class Thing < ApplicationRecord\n  private attr_reader :memo\n  protected attr_reader :tag\n  private\n  public attr_reader :shown\n  def secret; 1; end\nend\n",
        true,
    );
    assert_eq!(visibility(&model_ok, "memo", Instance), Private);
    assert_eq!(visibility(&model_ok, "tag", Instance), Protected);
    assert_eq!(visibility(&model_ok, "secret", Instance), Private);

    let model_retargeted = methods(
        "class Thing < ApplicationRecord\n  public attr_reader :memo\n  private :memo\nend\n",
        true,
    );
    assert_eq!(visibility(&model_retargeted, "memo", Instance), Private);

    for (bad_model, expected) in [
        (
            "class Thing < ApplicationRecord\n  private attr_writer :a\nend\n",
            "visibility of model accessors or aliases requires a local MethodDef",
        ),
        (
            "class Thing < ApplicationRecord\n  private attr_accessor :tier\nend\n",
            "visibility of model accessors or aliases requires a local MethodDef",
        ),
        (
            "class Thing < ApplicationRecord\n  attribute :secret, :string\n  private attr_reader :secret\nend\n",
            "visibility of model accessors or aliases requires a local MethodDef",
        ),
        (
            "class Thing < ApplicationRecord\n  if cond\n    private attr_reader :a\n  end\nend\n",
            "conditional or dynamic visibility declarations are not modeled",
        ),
    ] {
        let err = ingest_model(bad_model.as_bytes(), "thing.rb", &Schema::default(), &Default::default())
            .unwrap_err();
        assert!(
            err.to_string().contains(expected),
            "model must refuse with `{expected}`:\n{bad_model}\ngot: {err}"
        );
    }
    let schema = ingest_schema(
        b"ActiveRecord::Schema[8.1].define(version: 1) do\n  create_table :things do |t|\n    t.string :title\n  end\nend\n",
        "db/schema.rb",
    )
    .unwrap();
    let col_err = ingest_model(
        b"class Thing < ApplicationRecord\n  private attr_reader :title\nend\n",
        "thing.rb",
        &schema,
        &Default::default(),
    )
    .unwrap_err();
    assert!(
        col_err
            .to_string()
            .contains("visibility of model accessors or aliases requires a local MethodDef"),
        "model must refuse private attr_reader over a DB column: {col_err}"
    );

    // Spliced load hook in model refuses `private attr_reader :a`.
    let hook_tree: HashMap<PathBuf, Vec<u8>> = [
        ("db/schema.rb", "ActiveRecord::Schema.define do; create_table :things do |t|; t.string :title; end; end"),
        ("app/models/application_record.rb", "class ApplicationRecord < ActiveRecord::Base\n  self.abstract_class = true\nend\n"),
        ("config/initializers/hook.rb", "ActiveSupport.on_load(:thing_hook) do\n  private attr_reader :memo\nend\n"),
        ("app/models/thing.rb", "class Thing < ApplicationRecord\n  ActiveSupport.run_load_hooks(:thing_hook, self)\nend\n"),
    ]
    .into_iter()
    .map(|(p, c)| (PathBuf::from(p), c.as_bytes().to_vec()))
    .collect();
    let (hook_app, mut hook_diags) =
        roundhouse::ingest::prism::scope(|| ingest_app_from_tree(hook_tree));
    let mut hook_app = hook_app.expect("tree");
    hook_diags.extend(roundhouse::session::analyze_and_lower(&mut hook_app));
    hook_diags.extend(roundhouse::analyze::diagnose(&hook_app));
    assert!(
        hook_diags.iter().any(|d| d.message.contains("visibility in a load hook block is not carried")),
        "expected load-hook visibility refusal, got: {hook_diags:?}"
    );

    // Edge case 17: Struct.new non-member vs in-class member overlap.
    let struct_ok = ingest_library_classes(
        b"class Box\n  S = Struct.new(:x) do\n    private attr_reader :y\n  end\nend\n",
        "box.rb",
    )
    .expect("Struct.new non-member inline private attr_reader");
    let s = struct_ok.iter().find(|c| c.name.0.as_str() == "Box::S").expect("Box::S");
    assert_eq!(visibility(s.methods(), "y", Instance), Private);

    let struct_overlap_err = ingest_library_classes(
        b"class Box\n  S = Struct.new(:x) do\n    private attr_reader :x\n  end\nend\n",
        "box.rb",
    )
    .unwrap_err();
    assert!(
        struct_overlap_err
            .to_string()
            .contains("conditional or dynamic visibility declarations are not modeled"),
        "in-class Struct.new member overlap with private attr_reader must be refused: {struct_overlap_err}"
    );

    // Edge case 19: conditional inline `private attr_reader` in library class vs modifier/mixed refusal.
    let cond_ok = ingest_library_classes(
        b"class Box\n  if RUBY_VERSION >= \"3.0\"\n    private attr_reader :a\n  end\nend\n",
        "box.rb",
    )
    .expect("load-time conditional private attr_reader");
    assert_eq!(visibility(cond_ok[0].methods(), "a", Instance), Private);

    for bad_cond in [
        "class Box\n  private attr_reader :a if cond\nend\n",
        "class Box\n  if cond\n    puts 1\n    private attr_reader :a\n  end\nend\n",
    ] {
        let err = ingest_library_classes(bad_cond.as_bytes(), "box.rb").unwrap_err();
        assert!(
            err.to_string()
                .contains("conditional or dynamic visibility declarations are not modeled"),
            "must refuse {bad_cond}: {err}"
        );
    }
}

#[test]
fn inline_visibility_attr_accessor_refusals_across_all_surfaces() {
    // Edge case 7: wrong receiver (`private_class_method` / `public_class_method` wrapping `attr_*`).
    for src in [
        "class Box\n  private_class_method attr_reader :a\nend\n",
        "class Box\n  public_class_method attr_writer :a\nend\n",
        "class Box\n  def self.a; 1; end\n  private_class_method attr_reader :a\nend\n",
        "module Box\n  private_class_method attr_reader :a\nend\n",
    ] {
        let err = ingest_library_classes(src.as_bytes(), "box.rb").unwrap_err();
        assert!(
            err.to_string().contains("wrong method receiver"),
            "{src}: {err}"
        );
    }
    for src in [
        "class Box\n  class << self\n    private_class_method attr_reader :a\n  end\nend\n",
        "class Box\n  class << self\n    public_class_method attr_accessor :a\n  end\nend\n",
    ] {
        let err = ingest_library_classes(src.as_bytes(), "box.rb").unwrap_err();
        assert!(
            err.to_string().contains("nested singleton"),
            "{src}: {err}"
        );
    }

    // Edge case 9: model & controller `class << self` refuse inline visibility on `attr_*`.
    for bad_sc in [
        "class Thing < ApplicationRecord\n  class << self\n    private attr_reader :a\n  end\nend\n",
        "class Thing < ApplicationRecord\n  class << self\n    protected attr_accessor :a\n  end\nend\n",
        "class Thing < ApplicationRecord\n  class << self\n    private attr_reader\n  end\nend\n",
    ] {
        let err = ingest_model(bad_sc.as_bytes(), "thing.rb", &Schema::default(), &Default::default()).unwrap_err();
        assert!(err.to_string().contains("inline visibility on attr_*"), "{bad_sc}: {err}");
    }
    let ctrl_sc = "class FooController < ApplicationController\n  class << self\n    private attr_reader :a\n  end\nend\n";
    let err = ingest_controller(ctrl_sc.as_bytes(), "foo_controller.rb").unwrap_err();
    assert!(err.to_string().contains("inline visibility on attr_*"), "{err}");

    // Edge case 15: controllers refuse inline visibility on `attr_*`.
    for bad_ctrl in [
        "class FooController < ApplicationController\n  private attr_reader :a\nend\n",
        "class FooController < ApplicationController\n  protected attr_writer :a\nend\n",
        "class FooController < ApplicationController\n  public attr_accessor :a\nend\n",
        "class FooController < ApplicationController\n  private attr_reader\nend\n",
        "class FooController < ApplicationController\n  private_class_method attr_reader :a\nend\n",
        "class FooController < ApplicationController\n  public_class_method attr_accessor :a\nend\n",
    ] {
        let err = ingest_controller(bad_ctrl.as_bytes(), "foo_controller.rb").unwrap_err();
        assert!(
            err.to_string().contains("inline visibility on attr_* inside a controller"),
            "{bad_ctrl}: {err}"
        );
    }

    // Edge case 16: `Data.define` blocks (top-level & nested, including `class << self`).
    for bad_data in [
        "Pt = Data.define(:x) do\n  private attr_reader :y\nend\n",
        "Pt = Data.define(:x) do\n  class << self\n    private attr_reader :y\n  end\nend\n",
        "class Box\n  Pt = Data.define(:x) do\n    private attr_reader :y\n  end\nend\n",
        "class Box\n  Pt = Data.define(:x) do\n    class << self\n      private attr_reader :y\n    end\n  end\nend\n",
    ] {
        let err = ingest_library_classes(bad_data.as_bytes(), "pt.rb").unwrap_err();
        assert!(
            err.to_string()
                .contains("Data visibility macro `private` requires a built-in static declaration with literal symbols"),
            "Data.define must refuse: {bad_data}\ngot: {err}"
        );
    }

    // Edge case 18: invalid/dynamic/nested forms.
    for bad in [
        "class Box\n  private attr_reader \"a\"\nend\n",
        "module Box\n  private attr_reader \"a\"\nend\n",
        "class Box\n  private attr_reader :ready?\nend\n",
        "class Box\n  private attr_reader :foo=\nend\n",
        "class Box\n  private attr_reader :\"\"\nend\n",
        "class Box\n  private attr_reader :\"foo bar\"\nend\n",
        "class Box\n  private attr_reader(*CONST)\nend\n",
        "class Box\n  private attr_reader(:a) {}\nend\n",
        "class Box\n  private attr_reader(:a), :b\nend\n",
        "class Box\n  private self.attr_reader(:a)\nend\n",
        "class Box\n  private cattr_reader(:a)\nend\n",
        "class Box\n  private mattr_reader(:a)\nend\n",
    ] {
        let err = ingest_library_classes(bad.as_bytes(), "box.rb").unwrap_err();
        assert!(
            err.to_string()
                .contains("visibility method names must be literal symbols or strings"),
            "must refuse invalid form: {bad}\ngot: {err}"
        );
    }

    // Nested visibility declarations explicitly refused (not silently broken out of).
    for nested in [
        "class Box\n  private public attr_reader :a\nend\n",
        "class Box\n  private(public(attr_reader(:a)))\nend\n",
        "class Box\n  private public def foo; 1; end\nend\n",
        "class Box\n  def a; 1; end\n  def b; 2; end\n  private :a, protected(:b)\nend\n",
        "module Box\n  private public attr_reader :a\nend\n",
    ] {
        let err = ingest_library_classes(nested.as_bytes(), "box.rb").unwrap_err();
        assert!(
            err.to_string().contains("nested visibility declarations are not modeled"),
            "{nested}: {err}"
        );
    }
}

#[test]
fn module_function_and_indirect_visibility_holes_are_refused() {
    const NON_DEF: &str = "module_function on non-def declaration";
    const SAME_BODY: &str = "requires a same-body def";
    const LITERAL_SYMS: &str = "module_function method names must be literal symbols";
    const WITH_BLOCK: &str = "module_function with a block is not modeled";
    const DYNAMIC: &str = "conditional or dynamic visibility declarations are not modeled";

    for (tag, source, expected) in [
        // mfa1-mfa3: non-def targets (inline attr, bare attr, alias_method, keyword alias)
        ("mfa1", "module M\n  private attr_reader :a\n  module_function :a\nend\n", NON_DEF),
        ("mfa2", "module M\n  attr_reader :a\n  module_function :a\nend\n", NON_DEF),
        ("mfa3_alias_method", "module M\n  def a = 1\n  alias_method :b, :a\n  module_function :b\nend\n", NON_DEF),
        ("mfa3_alias_kw", "module M\n  def a = 1\n  alias b a\n  module_function :b\nend\n", NON_DEF),
        ("mfa3_attr_alias", "module M\n  private attr_reader :a\n  alias_method :b, :a\n  module_function :b\nend\n", NON_DEF),
        // mfc1-mfc2: conditional accessors / defs
        ("mfc1", "module M\n  if RUBY_VERSION >= \"3.0\"\n    attr_reader :a\n  end\n  module_function :a\nend\n", NON_DEF),
        ("mfc2", "module M\n  if RUBY_VERSION >= \"3.0\"\n    private attr_reader :a\n  end\n  module_function :a\nend\n", NON_DEF),
        ("mfc_def", "module M\n  if RUBY_VERSION >= \"3.0\"\n    def a = 1\n  end\n  module_function :a\nend\n", NON_DEF),
        // mfo1-mfo2: cross-opening module_function :a
        ("mfo1", "module M\n  def a = 1\nend\nmodule M\n  module_function :a\nend\n", SAME_BODY),
        ("mfo2", "module M\n  attr_reader :a\nend\nmodule M\n  module_function :a\nend\n", SAME_BODY),
        // mff1: forward reference
        ("mff1", "module M\n  module_function :a\n  def a = 1\nend\n", SAME_BODY),
        // mfs1, mfs2, mfs4: non-Symbol module_function arguments
        ("mfs1", "module M\n  def a = 1\n  module_function \"a\"\nend\n", LITERAL_SYMS),
        ("mfs2", "module M\n  def a = 1\n  module_function(*NAMES)\nend\n", LITERAL_SYMS),
        ("mfs4", "module M\n  def a = 1\n  module_function(a)\nend\n", LITERAL_SYMS),
        ("mfs_array", "module M\n  def a = 1\n  module_function([:a])\nend\n", LITERAL_SYMS),
        // mfr1-mfr3: receiver-qualified self.module_function :a
        ("mfr1", "module M\n  def a = 1\n  self.module_function :a\nend\n", DYNAMIC),
        ("mfr2", "module M\n  attr_reader :a\n  self.module_function :a\nend\n", DYNAMIC),
        ("mfr3", "module M\n  def a = 1\nend\nmodule M\n  self.module_function :a\nend\n", DYNAMIC),
        ("mfr_class_side", "module M\n  class << self\n    self.module_function\n    def a = 1\n  end\nend\n", DYNAMIC),
        // mfb1: named block-form module_function
        ("mfb1", "module M\n  def a = 1\n  module_function(:a) {}\nend\n", WITH_BLOCK),
        // Wrapped / conditional module_function
        ("mfx2", "module M\n  def a = 1\n  (module_function :a)\nend\n", DYNAMIC),
        ("mfx3", "module M\n  def a = 1\n  module_function :a if true\nend\n", DYNAMIC),
        ("mfx4", "module M\n  def a = 1\n  begin\n    module_function :a\n  end\nend\n", DYNAMIC),
        ("mfx7", "module M\n  def a = 1\n  if true\n    module_function :a\n  end\nend\n", DYNAMIC),
        ("mfx_opening_paren", "module M\n  def a = 1\nend\nmodule M\n  (module_function :a)\nend\n", DYNAMIC),
        // Indirect method lookup targeting visibility / module_function
        ("method_mf", "module M\n  def a = 1\n  method(:module_function).call(:a)\nend\n", DYNAMIC),
        ("self_method_public", "class C\n  private\n  def a = 1\n  self.method(:public).(:a)\nend\n", DYNAMIC),
        ("instance_method_priv", "class C\n  def a = 1\n  instance_method(:private).bind_call(self, :a)\nend\n", DYNAMIC),
        ("method_mf_opening", "module M\n  def a = 1\nend\nmodule M\n  method(:module_function).call(:a)\nend\n", DYNAMIC),
    ] {
        let err = ingest_library_classes(source.as_bytes(), "probe.rb").unwrap_err();
        assert!(
            err.to_string().contains(expected),
            "{tag}: expected `{expected}` for:\n{source}\ngot: {err}"
        );
    }

    // ext1: conditional bare visibility marker inside a DSL extension block
    // (`has_many :comments do; if true; private; end; def newest = first; end`)
    // must remain refused in both model and library walks.
    let ext1 = "class Post < ApplicationRecord\n  has_many :comments do\n    if true\n      private\n    end\n    def newest = first\n  end\nend\n";
    let model_err = ingest_model(ext1.as_bytes(), "post.rb", &Schema::default(), &Default::default()).unwrap_err();
    assert!(
        model_err.to_string().contains(DYNAMIC),
        "ext1 (model): expected `{DYNAMIC}`, got: {model_err}"
    );
    let lib_err = ingest_library_classes(ext1.as_bytes(), "post.rb").unwrap_err();
    assert!(
        lib_err.to_string().contains(DYNAMIC),
        "ext1 (library): expected `{DYNAMIC}`, got: {lib_err}"
    );
}
