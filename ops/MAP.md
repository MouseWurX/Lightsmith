# ops: map

Programs that run outside the app. Not part of the desktop app's build unless a workspace member says so.

| Folder | What it is |
|---|---|
| `job-queue/` | Windows scripts for the job queue on the GPU desktop. [MAP](job-queue/MAP.md) |
| `runpod-worker/` | The RunPod serverless worker image with Lamplight; its health crate is a workspace member. [MAP](runpod-worker/MAP.md) |
| `installer/` | The Windows installer (Inno Setup), built by `.github/workflows/kit.yml`. [MAP](installer/MAP.md) |
| `security-jobs/` | Overnight runs where local models repair known CVEs in a sealed box, for training lessons. [MAP](security-jobs/MAP.md) |
