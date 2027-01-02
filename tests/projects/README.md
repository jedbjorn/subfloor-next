# Box proof samples

Each folder has a plain check command in `check.txt` and small example sources.
Use `scripts/release/box-proof BOX --server URL --project-root FOLDER` with
`SF_BOX_PROOF_TOKEN` set to the authorized operator's API token. The project root
is an existing directory on the server. Each attempt creates five fresh sample
projects and starts a Build chat in each. The sample checkouts carry the process
probe and its connection list. The probe compares the processes before and after
the sample using the checkout's temp folder. The script reports command receipts
and any leftover processes.

Use `--project PROJECT_ID` for the short command checks on an existing project.
Supply `--project-root` as well to run the disposable samples and process proof.

Use the Windows desktop sample on Windows with .NET 8. The command checks its
WinForms program. The agent also opens and inspects its window when a signed-in
desktop is available. The other samples cover Python with Pillow, Node with
Playwright Chromium, Rust, and generated files under a deep path. A proof run
leaves its projects and receipts available for review.
