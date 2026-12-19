/* SolidCraft kernel library ABI, version 1.0 (spike). Mirrors crates/kernel-abi/src/lib.rs.
 *
 * A kernel library exports one function:
 *     const SckKernelV1 *solidcraft_kernel_v1(uint32_t host_major, uint32_t host_minor, const SckHost *host);
 * returning its table (static, never freed) or NULL when it cannot serve that host.
 * Bodies are opaque handles the library owns; the host frees bytes, meshes and bodies only
 * through the table. Every call returns an SckStatus; error kinds write a UTF-8 message to err.
 */
#ifndef SOLIDCRAFT_KERNEL_H
#define SOLIDCRAFT_KERNEL_H

#include <stddef.h>
#include <stdint.h>

#define SCK_ABI_MAJOR 1
#define SCK_ABI_MINOR 0

typedef int32_t SckStatus;
enum {
    SCK_OK = 0, SCK_NOT_TAKEN = 1, SCK_INVALID = 2, SCK_UNSUPPORTED = 3, SCK_NUMERICAL = 4,
    SCK_FAILED = 5, SCK_CANCELLED = 6, SCK_EXCHANGE = 7, SCK_TOO_LARGE = 8, SCK_NO_ROOM = 9,
    SCK_INVALID_RESULT = 10, SCK_CONTACT_UNDECIDED = 11, SCK_PANIC = 99
};

#define SCK_CAP_PRIMITIVE     (1ull << 0)
#define SCK_CAP_BOOLEAN       (1ull << 1)
#define SCK_CAP_FILLET        (1ull << 2)
#define SCK_CAP_TESSELLATE    (1ull << 3)
#define SCK_CAP_STORE         (1ull << 4)
#define SCK_CAP_EXPORT_RECORD (1ull << 5)
#define SCK_CAP_MASS          (1ull << 6)
#define SCK_CAP_CHECK         (1ull << 7)
#define SCK_CAP_MOVE          (1ull << 8)
#define SCK_CAP_RAY           (1ull << 9)
#define SCK_CAP_QUERY         (1ull << 10)

typedef struct SckBody SckBody; /* opaque */
typedef struct SckObj SckObj;   /* opaque: a body's queries, an edge's curve */

/* body_query / obj_call question numbers: each the HeldBody, HeldQueries or HeldCurve method of
 * the same name. Arguments and answers are CBOR (RFC 8949) in the serde form of
 * solidcraft-kernel-api's types; crates/kernel-abi/src/lib.rs (`query`) lists each one's shape.
 * A body or object in an answer is its handle as an unsigned integer, now the host's. */
enum {
    SCK_Q_TOPOLOGY = 1, SCK_Q_HISTORY = 2, SCK_Q_FACE_SURFACE = 3, SCK_Q_FACE_SURFACE_POINTS = 4,
    SCK_Q_VERTEX_POINT = 5, SCK_Q_FACE_PLANE = 6, SCK_Q_SKETCH_PLANE = 7, SCK_Q_EDGE_CURVE = 8,
    SCK_Q_FACE_EXACT = 9, SCK_Q_QUERIES = 10, SCK_Q_FACE_SENSE = 11, SCK_Q_EDGE_TOLERANCE = 12,
    SCK_Q_VERTEX_TOLERANCE = 13, SCK_Q_PLANAR_EDGES_TOLERANCE = 14, SCK_Q_GEOMETRY_BYTES = 15,
    SCK_Q_PROVE = 16, SCK_Q_FACE_AREA = 17, SCK_Q_FACE_LINE_HIT = 18, SCK_Q_FACE_SQUARE_LEVEL = 19,
    SCK_Q_EDGES_WITHIN = 20, SCK_Q_EDGE_CHAIN = 21, SCK_Q_MERGE_FACES = 22, SCK_Q_FACE_DISTANCES = 23,
    SCK_Q_MEETS = 24, SCK_Q_INTERIORS_DISJOINT = 25, SCK_Q_CLOSEST_TO_POINT = 26, SCK_Q_CLASSIFY = 27,
    SCK_Q_POINT_ON_FACE = 28, SCK_Q_POINT_WITHIN_FACE_OUTLINE = 29, SCK_Q_FACES_CLEAR_OF_RUN_ON = 30,
    SCK_Q_POINT_CLASSES = 31, SCK_Q_POINT_CLASS = 32, SCK_Q_FACE_NORMAL_AT = 33,
    SCK_Q_MATERIAL_SIDES_AT = 34, SCK_Q_EDGE_DATUM = 35, SCK_Q_REGION_CONTACTS = 36, SCK_Q_PARTS = 37,
    SCK_Q_FIRE_RAYS = 38, SCK_Q_CHECK = 39, SCK_Q_EDGE_CURVE_OBJECT = 40,
    SCK_Q_EDGE_AT = 101, SCK_Q_EDGE_INTERVAL = 102, SCK_Q_EDGE_FACES = 103, SCK_Q_EDGE_IS_LINE = 104,
    SCK_Q_EDGE_POINTS = 105, SCK_Q_OUTLINE_STRETCHES = 106, SCK_Q_EDGE_DISTANCE = 107, SCK_Q_FACE_UV = 108,
    SCK_Q_FACE_NORMAL = 109, SCK_Q_FACE_CONTAINS = 110, SCK_Q_FACES_AT = 111, SCK_Q_FACES_AGAINST = 112,
    SCK_Q_RAY = 113, SCK_Q_RAY_KNOWN = 114, SCK_Q_CYLINDER_ANGLE_IN_V = 115,
    SCK_Q_CYLINDER_AXIAL_EXTENT = 116, SCK_Q_FACE_POINT = 117, SCK_Q_CLOSEST_IN_BALL_KNOWN = 118,
    SCK_Q_SHARP_CONVEX_EDGES = 119, SCK_Q_POINT_NEAR_EDGES = 120,
    SCK_Q_CURVE_POINT = 201, SCK_Q_CURVE_TANGENT = 202
};

typedef struct { uint8_t *ptr; size_t len; size_t cap; } SckBytes;

enum { SCK_BOX = 0, SCK_CYLINDER = 1, SCK_SPHERE = 2, SCK_TORUS = 3, SCK_WEDGE = 4 };
typedef struct { uint32_t kind; double v[16]; } SckPrimitive;

typedef struct { double volume, area, centroid[3]; } SckMass;
typedef struct { uint64_t face; double point[3]; double distance; } SckFaceHit;

typedef struct {
    void *owner;
    const double (*positions)[3];
    const double (*normals)[3];
    size_t n_positions;
    const uint32_t (*triangles)[3];
    const uint64_t *tri_face;
    size_t n_triangles;
    const double (*edge_points)[3];
    size_t n_edge_points;
    const size_t *edge_offsets;      /* n_edges + 1 */
    const uint64_t *edge_faces;
    size_t n_edge_faces;
    const size_t *edge_face_offsets; /* n_edges + 1 */
    size_t n_edges;
    const uint64_t *edge_ids; size_t n_edge_ids;
    const uint8_t *seams;     size_t n_seams;
    const uint8_t *smooth;    size_t n_smooth;
    const uint8_t *sharp;     size_t n_sharp;
} SckMesh;

typedef struct {
    uint32_t abi_major, abi_minor;
    uint32_t size; /* sizeof(SckKernelV1) as the library built it */
    uint32_t reserved;
    uint64_t caps;
    const char *name, *version, *build;
} SckHeader;

typedef double SckMatrix[4][4];

typedef struct {
    uint32_t size, reserved;
    void (*log)(uint32_t level, const uint8_t *target, size_t target_len, const uint8_t *msg, size_t msg_len);
    void *(*stop_begin)(void);           /* the host's stop over this call; NULL: none */
    uint8_t (*stop_poll)(void *stop);    /* 1 once stopped; any thread */
    void (*stop_end)(void *stop);        /* once, after the call; never poll it after */
    uint32_t (*rigor)(void); /* the calling thread's rigor: 0 certified, 1 fast */
    uint32_t (*validation)(void); /* the calling thread's validation scope: 0 none, 1 each step, 2 each feature, 3 off, 4 off recording */
    void (*validation_note)(uint32_t what); /* 1 a check was left for the feature's end, 2 diverged */
} SckHost;

typedef struct {
    SckHeader header;
    SckStatus (*ping)(void);
    void (*bytes_free)(SckBytes bytes);
    void (*mesh_free)(SckMesh *mesh);
    void (*body_release)(SckBody *body);

    SckStatus (*kernel_primitive)(const SckPrimitive *p, SckBody **out, SckBytes *err);
    SckStatus (*kernel_boolean)(const SckBody *a, const SckBody *b, uint32_t op /*0 union,1 cut,2 intersect*/, SckBody **out, SckBytes *err);
    SckStatus (*kernel_fillet)(const SckBody *body, const double (*edges)[3], size_t n, double radius, uint32_t turn, SckBody **out, SckBytes *err);
    SckStatus (*kernel_fillet_removing)(const SckBody *body, const double (*edges)[3], size_t n, double radius, uint32_t turn, SckBody **out, SckBytes *gone /*double[3][]*/, SckBytes *err);
    SckStatus (*kernel_fillet_each)(const SckBody *body, const double (*edges)[3], const double *radii, size_t n, uint32_t turn, SckBody **out, SckBytes *err);
    SckStatus (*kernel_restore)(const uint8_t *version, size_t version_len, const uint8_t *bytes, size_t len, SckBody **out, SckBytes *err);

    SckStatus (*body_bounds)(const SckBody *body, double out[2][3]);
    SckStatus (*body_counts)(const SckBody *body, size_t *faces, size_t *edges);
    SckStatus (*body_tolerance)(const SckBody *body, double *out);
    SckStatus (*body_is_sheet)(const SckBody *body, uint8_t *out);
    SckStatus (*body_mass)(const SckBody *body, SckMass *out, SckBytes *err);
    SckStatus (*body_tessellate)(const SckBody *body, double chord, double angle /*NaN: none*/, SckMesh *out, SckBytes *err);
    SckStatus (*body_store)(const SckBody *body, SckBytes *version, SckBytes *bytes, SckBytes *err);
    SckStatus (*body_export)(const SckBody *body, SckBytes *out /*SCBREP05 record*/, SckBytes *err);
    SckStatus (*body_check)(const SckBody *body, uint8_t *valid, SckBytes *why, SckBytes *err);
    SckStatus (*body_moved)(const SckBody *body, const SckMatrix *matrix, SckBody **out, SckBytes *err);
    SckStatus (*body_transformed)(const SckBody *body, const SckMatrix *matrix, SckBody **out, SckBytes *err);
    SckStatus (*body_ray)(const SckBody *body, const double origin[3], const double direction[3], SckBytes *out /*SckFaceHit[]*/, SckBytes *err);
    /* every other question, by number (SCK_Q_*): CBOR arguments in, a CBOR answer in out */
    SckStatus (*body_query)(const SckBody *body, const SckBody *other, uint32_t q, const uint8_t *args, size_t args_len, SckBytes *out, SckBytes *err);
    SckStatus (*obj_call)(const SckObj *obj, uint32_t q, const uint8_t *args, size_t args_len, SckBytes *out, SckBytes *err);
    void (*obj_release)(SckObj *obj);
    /* a curve object's point (tangent 0) or tangent (1) at t, with no CBOR; SCK_NOT_TAKEN for none */
    SckStatus (*curve_eval)(const SckObj *obj, double t, uint8_t tangent, double out[3]);
    /* every other operation, by number (SCK_OP_*, crates/kernel-abi/src/lib.rs `op`): its bodies,
     * CBOR arguments, the host's "one curve?" question for the call (or NULL), a CBOR answer in out */
    SckStatus (*kernel_call)(uint32_t op, const SckBody *const *bodies, size_t n_bodies, const uint8_t *args, size_t args_len,
                             uint8_t (*pred)(void *ctx, const uint8_t *args, size_t args_len), void *pred_ctx, SckBytes *out, SckBytes *err);
    /* the host could not read the last CBOR answer of a call on this thread: release the handles it handed out */
    void (*abandon_handed)(void);
    /* the library's own profiler: what 1 start afresh, 0 stop, 2 its table as UTF-8 text in out */
    void (*profile)(uint32_t what, SckBytes *out);
} SckKernelV1;

typedef const SckKernelV1 *(*SckEntryFn)(uint32_t host_major, uint32_t host_minor, const SckHost *host);

#endif
