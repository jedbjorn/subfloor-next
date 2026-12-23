-- Compare the original row under the same lock as the edit. A stale
-- revision returns no row, a no-op returns false and writes nothing.
WITH current_doc AS (
    SELECT d.*,n.revision_feature,n.changed_by,n.changed_via FROM documents d JOIN document_numbers n ON n.document_id=d.id
    WHERE d.project_id=$6 AND id=$7 AND revision=$8 AND NOT frozen FOR UPDATE
), changed AS (
    UPDATE documents d SET feature_id=$1,title=$2,body=$3,kind=$4,retired=$5,
        updated_at=clock_timestamp(),revision=d.revision+1
    FROM current_doc c WHERE d.id=c.id AND
        (c.feature_id,c.title,c.body,c.kind,c.retired) IS DISTINCT FROM ($1,$2,$3,$4,$5)
    RETURNING c.*
), archived AS (
    INSERT INTO document_revisions(document_id,revision,updated_at,title,body,kind,feature_id,retired,feature_ref,changed_by,changed_via)
    SELECT id,revision,updated_at,title,body,kind,feature_id,retired,revision_feature,changed_by,changed_via FROM changed
), captured AS (
    UPDATE document_numbers n SET revision_feature=feature_reference($6,$1)
    FROM changed c WHERE n.document_id=c.id
)
SELECT EXISTS(SELECT FROM changed) FROM current_doc
