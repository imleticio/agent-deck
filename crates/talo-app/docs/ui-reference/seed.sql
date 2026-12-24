DELETE FROM messages; DELETE FROM conversations; DELETE FROM projects;
INSERT INTO projects (id,name,description,created_at,updated_at) VALUES ('95592cb6-35de-4394-bb40-77d6873ab5b4','agent-deck','Talo nativo','2026-12-18T10:00:00Z','2026-12-18T10:00:00Z');
INSERT INTO conversations (id,project_id,title,created_at,updated_at,repository_path,branch) VALUES
 ('d8d73145-be89-417f-adb5-5ca928d54acf','95592cb6-35de-4394-bb40-77d6873ab5b4','Extraer talo-core','2026-12-18T10:00:00Z','2026-12-18T11:00:00Z','/Users/leonel/Developer/terminal','main'),
 ('bf5d8792-9ced-4e9e-8308-82ec70162693','95592cb6-35de-4394-bb40-77d6873ab5b4','Terminal con libghostty','2026-12-18T09:00:00Z','2026-12-18T09:30:00Z','/Users/leonel/Developer/terminal','main'),
 ('88a65a60-cd0a-4d2a-af8f-67f70a4a6e9b',NULL,'Ideas sueltas','2026-12-17T09:00:00Z','2026-12-17T09:00:00Z',NULL,NULL);
INSERT INTO messages (id,conversation_id,sequence,role,content,status,created_at,updated_at) VALUES
 ('496e6672-09d8-4025-b5d5-0a1ae67938b2','d8d73145-be89-417f-adb5-5ca928d54acf',1,'user','¿Cómo creo un workspace de Cargo con un crate nuevo?','completed','2026-12-18T10:00:00Z','2026-12-18T10:00:00Z'),
 ('6f294e81-1d23-496e-bdd8-f264136b56dd','d8d73145-be89-417f-adb5-5ca928d54acf',2,'assistant','Agregá un `Cargo.toml` en la raíz con la sección `[workspace]`:

```toml
[workspace]
resolver = "3"
members = ["crates/talo-core"]
```

Después creá el crate con `cargo new --lib crates/talo-core`.','completed','2026-12-18T10:00:05Z','2026-12-18T10:00:20Z'),
 ('ffdd7637-adb6-4296-a667-3f75fca01870','d8d73145-be89-417f-adb5-5ca928d54acf',3,'user','Perfecto, ¿y los tests de integración?','completed','2026-12-18T10:01:00Z','2026-12-18T10:01:00Z'),
 ('02149f8d-00be-4331-af05-49863f33a12f','d8d73145-be89-417f-adb5-5ca928d54acf',4,'assistant','Van en `crates/talo-core/tests/`. Cada archivo es un binario de test aparte y sólo ve la API pública del crate.','interrupted','2026-12-18T10:01:05Z','2026-12-18T10:01:10Z'),
 ('09caa739-ab79-484a-8518-4ef7a76c97dd','bf5d8792-9ced-4e9e-8308-82ec70162693',1,'user','Probá libghostty-vt en una ventana de iced.','completed','2026-12-18T09:00:00Z','2026-12-18T09:00:00Z');
