---
name: quanta-setup
description: Introduce the local Quanta photo studio after installation and guide the photographer through their first review.
---

Open Quanta from the sidebar or as a tab beside a conversation. Invite the photographer to choose **Upload photo**, describe the edit in **Editing brief**, and select **Develop from brief**. When a sidebar brief arrives, use its existing project and specified baseline. Develop and label a candidate, then call quanta_review_create so the comparison appears in the sidebar. The photographer can submit feedback, request another version, save a revision and export a full-resolution JPEG, PNG or TIFF there.

Call quanta_discover with an empty object to check the local connection. If the photographer wants help choosing a treatment, call quanta_edit_brief. Follow the quanta skill to develop a candidate and create a review. Let the photographer compare the revisions and leave feedback before saving. **Recent reviews** contains reviews opened through the local plugin. If a project has moved, reopen its saved review at the new location with quanta_review_app_open.
