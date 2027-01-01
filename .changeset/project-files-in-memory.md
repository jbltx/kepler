---
default: minor
---

# A project loads from files in memory

`kepler_project::load_in` reads a project through `kepler_content::Files`: `Disk`, as `load` does, or `Memory`, such as the files that a web page fetched. `kepler_content::check_folder_in` does the same for a folder of documents.
