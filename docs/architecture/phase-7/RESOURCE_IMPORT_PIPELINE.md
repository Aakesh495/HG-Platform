# Resource Import Pipeline

Source: [`engines/hg-resource/src/pipeline.rs`](../../../engines/hg-resource/src/pipeline.rs)

## Built-In Importers

| Importer | Output Type | Extensions | Validation |
|---|---|---|---|
| `BinaryImporter` | `Vec<u8>` | wildcard (`&[]`) | Preserves bounded raw bytes + SHA-256 hash |
| `TextUtf8Importer` | `String` | configurable (e.g., `["wgsl"]`) | Strict UTF-8 validation |
| `JsonImporter<T>` | `T: DeserializeOwned` | `["json"]` | Strict `serde_json::from_slice` validation; never executes code |

## Metadata & Content Hashing

- `content_sha256_hex(bytes)` computes a lowercase SHA-256 hex digest using workspace `sha2` + `hex`.
- `extension_of(logical_path)` extracts lowercased extension without leading dot.
- `ImportedMetadata` records `asset_id`, normalized `logical_path`, `kind`, `format`, `content_hash`, `raw_size_bytes`, and `format_version`.
- Custom importers implement `ResourceImporter: Send + Sync + 'static` and register via `ResourceRegistry::register_importer(Arc<dyn ResourceImporter>)`.
