//! `src/object/flexbridgenode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Intra-shard callees the generator called directly (its `jal` aliases).

pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// 0x00347b80 FlexBridge_Render
// ---------------------------------------------------------------------------

// Bridge node fields (offsets from `self`).

// the instance record the mesh is built from

// segments; the grid has 2 rows of `count` vertices

// the grid mesh object (its vt[6] fills the vertices)

// pts[0]: 2 * count grid vertices (16 bytes each)

// pts[1]: 2 * count normals (16 bytes each)

// triangle index bytes, 3 per triangle

// tBoundBox: min at +0x90, max at +0xa0

// Instance record and world fields.

// def->min (x, y, z floats)

// def->max (x, y, z floats)

// gp-relative: the graphics manager

// graphics manager -> world

// CreateGridMesh: this delta (halfword) ...

// ... and the function (word)

// GetMeshQuad: this delta (halfword) ...

// ... and the function (word)

// mesh vtable slot 6: this delta (halfword) ...

// ... and the vertex-fill function (word)

// Callees (guest addresses).

// Mesh.Width (spring node count)

// Mesh.Nodes, tSpringNode[Width]

// node->P (vec4)

// node->O (the sway angle)

// Nash object id

// BottomLeftOffset (vec4)

// BottomRightOffset (vec4)

// vtable of getRootTransform

// GridMesh object (vtable slot 3)

// Verts, vec4[2 * Width]

// FaceNorms, vec4[2 * quads]

// BoundBox.MinPoint

// BoundBox.MaxPoint

// stack frame size

#[cfg(test)]
pub(crate) mod tests {

    // -- 0x00347b80 FlexBridge_Render ----------------------------------

    // Fixture layout (inside the test data area, clear of the fakes' log).

    // Fixture layout in the test data area (clear of the fakes' log at 0x900000).
}
