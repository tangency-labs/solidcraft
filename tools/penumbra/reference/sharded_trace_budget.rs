//! CPU-only sizing reference for a sharded Penumbra trace.
//! Units are bytes. Call only with checked sizes from immutable builders.
//! `rustc --edition 2024 --test sharded_trace_budget.rs -o /tmp/shard-check`
//! This is not a GPU dispatch/traversal implementation. Resident and paged
//! modes describe allocations; global hit ordering is a separate requirement.

const TRIANGLE_STRIDE: u64 = 144;
const NODE_STRIDE: u64 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shard {
    pub triangles: u64,
    pub nodes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Residency {
    Resident,
    /// Reuse two independent buffers sized for the largest triangle and
    /// node allocations, even when their maxima come from different shards.
    PagedOne,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub binding_bytes: u64,
    pub buffer_bytes: u64,
    pub host_bytes: u64,
    pub device_bytes: u64,
    pub max_shards: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Work {
    /// Host peak excluding serialized shard buffers and the upload staging
    /// budget. Includes preparation/build scratch, film and encoder.
    pub host_other: u64,
    /// Device peak excluding geometry and staging. Includes paths and film.
    pub device_other: u64,
    /// Conservative full bytes reserved on EACH side for upload staging.
    pub staging_each: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Empty,
    ShardCount,
    InvalidShard(usize),
    Binding {
        shard: usize,
        needed: u64,
        limit: u64,
    },
    Overflow,
    Host {
        needed: u64,
        limit: u64,
    },
    Device {
        needed: u64,
        limit: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub triangles: u64,
    pub packed_bytes: u64,
    pub geometry_device_bytes: u64,
    pub host_peak: u64,
    pub device_peak: u64,
}

fn plus(a: u64, b: u64) -> Result<u64, Error> {
    a.checked_add(b).ok_or(Error::Overflow)
}

pub fn plan(shards: &[Shard], mode: Residency, limits: Limits, work: Work) -> Result<Plan, Error> {
    if shards.is_empty() {
        return Err(Error::Empty);
    }
    if shards.len() > limits.max_shards {
        return Err(Error::ShardCount);
    }
    let bound = limits.binding_bytes.min(limits.buffer_bytes);
    let mut triangles = 0;
    let mut packed = 0;
    let mut largest_tri = 0;
    let mut largest_node = 0;
    for (i, s) in shards.iter().enumerate() {
        // Individual buffers and the direct shard-local shader indices have
        // real limits. This does not claim to validate BVH topology.
        if s.triangles == 0 || s.nodes == 0 {
            return Err(Error::InvalidShard(i));
        }
        let tri = s
            .triangles
            .checked_mul(TRIANGLE_STRIDE)
            .ok_or(Error::Overflow)?;
        let node = s.nodes.checked_mul(NODE_STRIDE).ok_or(Error::Overflow)?;
        if s.triangles > u32::MAX.into() || s.nodes > u32::MAX.into() {
            return Err(Error::InvalidShard(i));
        }
        let largest = tri.max(node);
        if largest > bound {
            return Err(Error::Binding {
                shard: i,
                needed: largest,
                limit: bound,
            });
        }
        triangles = plus(triangles, s.triangles)?;
        packed = plus(packed, plus(tri, node)?)?;
        largest_tri = largest_tri.max(tri);
        largest_node = largest_node.max(node);
    }
    let geometry = match mode {
        Residency::Resident => packed,
        Residency::PagedOne => plus(largest_tri, largest_node)?,
    };
    let host_peak = plus(plus(packed, work.host_other)?, work.staging_each)?;
    let device_peak = plus(plus(geometry, work.device_other)?, work.staging_each)?;
    if host_peak > limits.host_bytes {
        return Err(Error::Host {
            needed: host_peak,
            limit: limits.host_bytes,
        });
    }
    if device_peak > limits.device_bytes {
        return Err(Error::Device {
            needed: device_peak,
            limit: limits.device_bytes,
        });
    }
    Ok(Plan {
        triangles,
        packed_bytes: packed,
        geometry_device_bytes: geometry,
        host_peak,
        device_peak,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const MIB: u64 = 1 << 20;
    const NONE: Work = Work {
        host_other: 0,
        device_other: 0,
        staging_each: 0,
    };
    const LIMITS: Limits = Limits {
        binding_bytes: 128 * MIB,
        buffer_bytes: 256 * MIB,
        host_bytes: 2048 * MIB,
        device_bytes: 768 * MIB,
        max_shards: 4,
    };
    #[test]
    fn exact_binding_edge_and_buffer_limit() {
        let n = LIMITS.binding_bytes / TRIANGLE_STRIDE;
        let s = [Shard {
            triangles: n,
            nodes: 1,
        }];
        assert!(plan(&s, Residency::Resident, LIMITS, NONE).is_ok());
        let next = [Shard {
            triangles: n + 1,
            nodes: 1,
        }];
        assert!(matches!(
            plan(&next, Residency::Resident, LIMITS, NONE),
            Err(Error::Binding { shard: 0, .. })
        ));
        assert!(matches!(
            plan(
                &s,
                Residency::Resident,
                Limits {
                    buffer_bytes: 64 * MIB,
                    ..LIMITS
                },
                NONE
            ),
            Err(Error::Binding { .. })
        ));
        let node_bound = [Shard {
            triangles: n,
            nodes: LIMITS.binding_bytes / NODE_STRIDE + 1,
        }];
        assert!(matches!(
            plan(&node_bound, Residency::Resident, LIMITS, NONE),
            Err(Error::Binding { .. })
        ));
    }
    #[test]
    fn preserves_every_triangle_beyond_monolithic_binding_on_both_limits() {
        let shards = [Shard {
            triangles: 650_000,
            nodes: 325_000,
        }; 4];
        for binding_bytes in [128 * MIB, 256 * MIB] {
            let limits = Limits {
                binding_bytes,
                ..LIMITS
            };
            let whole = [Shard {
                triangles: 2_600_000,
                nodes: 1_300_000,
            }];
            assert!(matches!(
                plan(&whole, Residency::Resident, limits, NONE),
                Err(Error::Binding { .. })
            ));
            let result = plan(&shards, Residency::Resident, limits, NONE).unwrap();
            assert_eq!(result.triangles, 2_600_000);
            assert_eq!(result.geometry_device_bytes, 416_000_000);
        }
    }
    #[test]
    fn paging_does_not_discount_host_and_counts_independent_maxima() {
        let shards = [
            Shard {
                triangles: 10,
                nodes: 3,
            },
            Shard {
                triangles: 6,
                nodes: 9,
            },
        ];
        let work = Work {
            host_other: 100,
            device_other: 50,
            staging_each: 20,
        };
        let resident = plan(&shards, Residency::Resident, LIMITS, work).unwrap();
        let paged = plan(&shards, Residency::PagedOne, LIMITS, work).unwrap();
        assert_eq!(paged.host_peak, resident.host_peak);
        assert_eq!(paged.device_peak, 10 * 144 + 9 * 32 + 50 + 20);
        assert!(paged.device_peak < resident.device_peak);
        let tight = Limits {
            device_bytes: paged.device_peak,
            ..LIMITS
        };
        assert_eq!(plan(&shards, Residency::PagedOne, tight, work), Ok(paged));
        assert!(matches!(
            plan(&shards, Residency::Resident, tight, work),
            Err(Error::Device { .. })
        ));
        let host = Limits {
            host_bytes: paged.host_peak - 1,
            ..LIMITS
        };
        assert!(matches!(
            plan(&shards, Residency::PagedOne, host, work),
            Err(Error::Host { .. })
        ));
    }
    #[test]
    fn fail_closed_invalid_cardinality_and_arithmetic() {
        assert_eq!(
            plan(&[], Residency::Resident, LIMITS, NONE),
            Err(Error::Empty)
        );
        let one = [Shard {
            triangles: 1,
            nodes: 1,
        }];
        assert_eq!(
            plan(&one.repeat(5), Residency::Resident, LIMITS, NONE),
            Err(Error::ShardCount)
        );
        let zero = [Shard {
            triangles: 1,
            nodes: 0,
        }];
        assert_eq!(
            plan(&zero, Residency::PagedOne, LIMITS, NONE),
            Err(Error::InvalidShard(0))
        );
        let huge = [Shard {
            triangles: u64::MAX,
            nodes: 1,
        }];
        assert_eq!(
            plan(&huge, Residency::Resident, LIMITS, NONE),
            Err(Error::Overflow)
        );
        let index = [Shard {
            triangles: u64::from(u32::MAX) + 1,
            nodes: 1,
        }];
        assert_eq!(
            plan(&index, Residency::Resident, LIMITS, NONE),
            Err(Error::InvalidShard(0))
        );
        let overflow = Work {
            host_other: u64::MAX,
            ..NONE
        };
        assert_eq!(
            plan(&one, Residency::PagedOne, LIMITS, overflow),
            Err(Error::Overflow)
        );
    }
}
