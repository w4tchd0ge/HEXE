use std::sync::Arc;
use hexe_core::ops::{ArgKind, ArgSpec, Args, ArgsError, OpDef, OpError, OpGroup, OpMeta, Operation};

const ARGS: &[ArgSpec<'static>] = &[ArgSpec {
    key: "n", label: "Shift", help: "Places each letter moves",
    secret: false, required: false, random_len: None,
    kind: ArgKind::Int { min: 1, max: 25, default: 13 },
}];

struct Rot;
impl OpDef for Rot {
    fn meta(&self) -> OpMeta<'_> {
        OpMeta {
            id: "rot-n", // filed as plugin.<plugin-id>.rot-n
            title: "ROT-n", group: OpGroup::Plugins,
            help: "Shift ASCII letters by n places", description: "",
            names: &[], keywords: &["caesar"], args: ARGS, flow: false, plugin: true, checks: &[],
        }
    }
    fn build(&self, args: &Args) -> Result<Box<dyn Operation>, ArgsError> {
        Ok(Box::new(RotOp(args.int("n") as u8))) // validated: 1..=25
    }
}

#[derive(Debug)]
struct RotOp(u8);
impl Operation for RotOp {
    fn id(&self) -> &str { "rot-n" }
    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        if input.len() > limit { return Err(OpError::OutputTooLarge { limit }); }
        Ok(input.iter().map(|&b| match b {
            b'a'..=b'z' => (b - b'a' + self.0) % 26 + b'a',
            b'A'..=b'Z' => (b - b'A' + self.0) % 26 + b'A',
            b => b,
        }).collect())
    }
}

// In Plugin::register:
// registrar.operation(Arc::new(Rot))?;
