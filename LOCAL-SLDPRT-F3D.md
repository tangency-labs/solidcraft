# Versión local: abrir SolidWorks `.sldprt` y Fusion `.f3d`/`.f3z` en SolidCraft

Notas de traspaso para seguir este trabajo en otra máquina o en un fork.

## Objetivo

Una versión de SolidCraft **solo para uso personal**, capaz de abrir piezas de SolidWorks
(`.sldprt`) y diseños de Autodesk Fusion (`.f3d`, `.f3z`). No es para enviar al proyecto
original: sus reglas no aceptan lectores de formatos de CAD comercial.

## Enfoque

SolidCraft ya depende de **cadmpeg 0.7.3** (licencia Apache-2.0), que trae lectores para
SolidWorks y Fusion, aunque SolidCraft no los activaba. El trabajo consiste en:

1. Activar los lectores `sldprt` y `f3d` de `cadmpeg-registry`.
2. Conectarlos al flujo de importación de SolidCraft, por las mismas rutas que ya usan
   FreeCAD (`.FCStd`) y Rhino (`.3dm`).

Limitación conocida: cadmpeg 0.7.3 **no lee ensamblajes `.sldasm`**, solo piezas.

## Rama y estado de git

- Rama: `local/sldprt-f3d`, creada desde `main` (último commit de main:
  `c47061c827 Merge #31855: Weldments: Joint Plate, stage 2`).
- **Todos los cambios están sin commit.** Para llevarlos al fork hay que hacer el commit y
  el push de esta rama.
- Archivos de muestra: `NEW FILE EXTENSIONS/` (sin seguimiento en git) contiene
  `pintle rev 2.SLDPRT`, `pintle rev 2.f3z` y `pintle rev 2.step`. El STEP sirve de geometría
  de referencia.

## Archivos modificados

| Archivo | Cambio |
|---|---|
| `crates/cadmpeg/Cargo.toml` | Añade `"sldprt", "f3d"` a las features de `cadmpeg-registry`. |
| `Cargo.lock` | Nuevas dependencias de esos dos lectores. |
| `crates/cadmpeg/src/lib.rs` | Nuevas variantes `Format::SolidWorks` (`.sldprt`) y `Format::Fusion` (`.f3d`, `.f3z`): nombre, extensiones, id de codec (`"sldprt"`, `"f3d"`), `of_codec` y el nombre de la fuente en `read_bodies`. |
| `crates/cadmpeg/src/export_write.rs` | Nueva variante `Target::ReadOnly(&str)`: exportar a esos formatos da un error claro ("files are read, not written") en lugar de fallar. |
| `crates/cadmpeg/src/staged.rs` | `restate_as_step` acepta también los codecs `"sldprt"` y `"f3d"`. |
| `crates/cadmpeg/src/decode.rs` | Arreglo de validación (ver más abajo). |
| `crates/io/src/native_cad.rs` | `NATIVE_CAD_EXTS` pasa a `["fcstd", "3dm", "sldprt", "f3d", "f3z"]`. Se elige el formato por detección y, si falla, por extensión. Mensajes de error actualizados. |
| `crates/io/src/native_cad/convert/step_route.rs` | Mensaje de error actualizado. |
| `crates/io/src/formats.rs` | Dos nuevas entradas en `FORMATS`, "SolidWorks part" (`sldprt`) y "Autodesk Fusion" (`f3d`, `f3z`): solo importación, B-rep, `native_only`. `import_filters` solo agrupa como "FreeCAD and Rhino" a `fcstd` y `3dm`, así que los dos formatos nuevos tienen filtro propio en el diálogo de abrir. |

### Arreglo de validación (`crates/cadmpeg/src/decode.rs`, función `validated`)

SolidCraft valida el modelo que entrega cadmpeg y rechaza el archivo entero si hay errores.
Con el `.SLDPRT` de muestra, el único error venía del **historial de operaciones**, no de la
geometría:

> an Apply with Join builds a solid whose stored input state holds no solid body; a first solid feature is NewBody

(regla `design.join-input-holds-no-target-body`, en `cadmpeg-ir` 0.7.3,
`src/validate/design/joins.rs`). El lector de SolidWorks interpreta el historial solo en
parte y lo deja incoherente.

Como SolidCraft solo importa los sólidos y no el historial, se añadió lo siguiente. Para
`sldprt` y `f3d`, si **todos** los errores son de reglas `design.*`:
- se descarta el historial (`ir.design = Default::default()`);
- se añade un aviso ("the feature history was left out and only the bodies imported (...)");
- se vuelven a validar solo los sólidos.

Si hay cualquier error de geometría, el archivo se sigue rechazando como antes.

## Compilar (Windows)

- Hacen falta las **Visual Studio 2022 Build Tools** con el componente C++ (MSVC). En la
  máquina original se usó MSVC 14.44.
- En Git Bash: `export PATH="$HOME/.cargo/bin:$PATH"`.
- App con ventanas: `cargo build --release -p solidcraft` (crate en `apps/solidcraft`), que
  genera `target/release/solidcraft.exe`.
- Herramienta de consola: `cargo build --release -p solidcraft-cli`, que genera
  `target/release/solidcraft-cli.exe`.
- La primera compilación en release tarda unos 45 minutos y **usa mucha memoria**: en la
  máquina original se interrumpió una vez por falta de memoria. Conviene cerrar otros
  programas.
- Una instalación oficial de SolidCraft (p. ej. en `C:\Program Files\SolidCraft`) **no** lee
  estos formatos: usa la que compiles tú.

## Cómo probar

Usa la herramienta de consola: `solidcraft.exe eval ...` abre ventanas en lugar de trabajar
por consola.

```sh
target/release/solidcraft-cli.exe eval "NEW FILE EXTENSIONS/pintle rev 2.step"   --json-out step.json
target/release/solidcraft-cli.exe eval "NEW FILE EXTENSIONS/pintle rev 2.f3z"    --json-out f3z.json
target/release/solidcraft-cli.exe eval "NEW FILE EXTENSIONS/pintle rev 2.SLDPRT" --json-out sldprt.json
```

Compara en el JSON `volume_mm3`, `area_mm2`, `bbox` y `faces` con los del STEP.

## Resultados (2026-12-18)

| | STEP (referencia) | `.f3z` (Fusion) | `.SLDPRT` (con el arreglo) |
|---|---|---|---|
| Se abre | sí | sí | sí (sin el arreglo: no) |
| Tamaño (bbox) | ±19,05 × ±19,05 × 0–48,716 mm | igual | igual |
| Caras | 67 | 67 | **52** |
| Volumen | 22 441,018 mm³ | 22 441,018 mm³ | **29 902,6 mm³** (+33 %) |
| Área | 9 464,39 mm² | 9 464,15 mm² | **8 228,3 mm²** |

- **Fusion (`.f3z`): funciona.** La pieza principal coincide con el STEP. Trae además un
  segundo sólido, `GHT-0.75-11.5_NHR_female` (8 531 mm³), que está guardado dentro del propio
  diseño de Fusion (quizá una pieza vinculada o el cuerpo de una rosca). Las advertencias
  sobre registros nativos omitidos son datos de Fusion que no se convierten y son inofensivas.
- **SolidWorks (`.SLDPRT`): se abre, pero la geometría no coincide.** Mismo tamaño exterior,
  pero más material y menos caras. Parece que le faltan cortes o agujeros.

## Pendiente

1. **Averiguar por qué el `.SLDPRT` no coincide.** Pregunta abierta: ¿el STEP se exportó desde
   este mismo `.SLDPRT` en SolidWorks, o desde Fusion?
   - Si es de otra revisión, el `.SLDPRT` puede estar bien y basta con exportar un STEP nuevo
     desde él para comparar.
   - Si es del mismo archivo, lo más probable es que el lector de cadmpeg tome una forma
     intermedia guardada en el archivo en lugar de la final. Hay que investigarlo en
     `cadmpeg-codec-sldprt` 0.7.3 (en `~/.cargo/registry/src/.../cadmpeg-codec-sldprt-0.7.3/`),
     por ejemplo en las partes `parasolid`, `rollback` y `resolved_features`.
   - Abrirlo en la app con ventanas ayuda a ver qué detalles faltan.
2. **Recompilar la app con ventanas** (`cargo build --release -p solidcraft`) para que incluya
   el arreglo de `decode.rs`. En la máquina original, la herramienta de consola ya lo tenía
   y la app no.
3. Hacer el commit de los cambios en `local/sldprt-f3d` y subirlos al fork.
4. Opcional: probar más archivos `.sldprt` y `.f3d`, sobre todo piezas sencillas, para saber
   si el problema es de este archivo o general.
