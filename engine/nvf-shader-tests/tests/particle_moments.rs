//! Particle depth blending's shader side (nvf-assets nif_material.rs `MOMENT_*`, nvforever
//! particle_moments.rs): the NIF material composed through Bevy's shader cache and validated by
//! Naga with each of the three roles' defs, as the main pass of an alpha-blended shape in a view
//! that binds its transmission texture. No render device is created and no fragment is run.
//!
//! Without a role's def the composed text names none of the roles' functions: the switch off is
//! the shader from before the row.

mod support;
use support::{Compiled, Compiler};

const NIF: &str = "nvf_assets/nif_material.wesl";
const VIEW: &str = "VIEW_TRANSMISSION_TEXTURE";

fn has_fn(compiled: &Compiled, needle: &str) -> bool {
    compiled.module.functions.iter().any(|(_, f)| f.name.as_deref().is_some_and(|n| n.contains(needle)))
}

#[test]
fn without_a_role_the_shader_holds_none_of_it() {
    let mut compiler = Compiler::with_ambient_occlusion_hook();
    for defs in [&[][..], &[VIEW][..], &[VIEW, "MAY_DISCARD"][..]] {
        let plain = compiler.compile(NIF, defs);
        assert!(!has_fn(&plain, "nvf_moment") && !plain.wgsl.contains("nvf_moment"), "{defs:?}");
    }
}

#[test]
fn each_role_composes_and_validates() {
    let mut compiler = Compiler::with_ambient_occlusion_hook();
    // (the role's def, the functions its shader holds, those it does not)
    let roles: [(&'static str, &[&str], &[&str]); 3] = [
        ("NVF_MOMENT_HIDE", &[], &["nvf_moment_write", "nvf_moment_share", "nvf_moment_depth", "nvf_moment_absorbance"]),
        ("NVF_MOMENT_WRITE", &["nvf_moment_write", "nvf_moment_depth", "nvf_moment_absorbance"], &["nvf_moment_share"]),
        ("NVF_MOMENT_ADD", &["nvf_moment_share", "nvf_moment_depth", "nvf_moment_absorbance"], &["nvf_moment_write"]),
    ];
    for (def, held, absent) in roles {
        for more in [&[][..], &["MAY_DISCARD"][..]] {
            let mut defs = vec![VIEW, def];
            defs.extend_from_slice(more);
            // `compile` validates: a role that does not compose or validate fails here.
            let compiled = compiler.compile(NIF, &defs);
            for name in held {
                assert!(has_fn(&compiled, name), "{def} {more:?}: {name}");
            }
            for name in absent {
                assert!(!has_fn(&compiled, name), "{def} {more:?}: no {name}");
            }
        }
    }
}
