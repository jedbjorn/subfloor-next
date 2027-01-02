-- Example project, shared by the released and current builds.
BEGIN;
INSERT INTO projects(id,path,name,mode,dev,verify)
    VALUES (:'project', :'project_path', 'Example', 'solo', 'Local', '');
INSERT INTO project_environments(project_id,machine_id)
    SELECT id,machine_id FROM projects WHERE id=:'project';
INSERT INTO members(project_id,login,role) VALUES (:'project', 'local', 'admin')
    ON CONFLICT DO NOTHING;
INSERT INTO conversations(id,project_id,owner_login,role,title)
    VALUES (:'chat', :'project', 'local', 'DEV', 'Example chat');
INSERT INTO runs(conversation_id,kind,prompt,status,created_at,finished_at,progress,answer,dev,verify)
    SELECT :'chat','ask','Example question '||i,'complete',now()-i*interval '1 minute',
           now()-i*interval '1 minute','Done',repeat('Example answer. ',128),'',''
    FROM generate_series(1,1000) g(i);

INSERT INTO features(project_id,title,status,summary,criteria)
    SELECT :'project','Example card '||i,'near_term',repeat('Example summary. ',8),repeat('Example criterion. ',12)
    FROM generate_series(1,500) g(i);
INSERT INTO documents(project_id,feature_id,title,body,kind)
    SELECT :'project',feature_id,'Example document '||number,
           '# Example document'||chr(10)||repeat('Example text. ',128),'doc'
    FROM feature_numbers WHERE project_id=:'project' AND number<=400;
INSERT INTO decisions(project_id,author,body,status,created_at)
    SELECT :'project','local','# Example decision '||i||chr(10)||chr(10)||repeat('Example decision text. ',32),
           'active',now()-i*interval '4 hours'
    FROM generate_series(1,1000) g(i);
INSERT INTO flags(project_id,title,body,next_up)
    SELECT :'project','Example flag '||i,'Example observation.','you'
    FROM generate_series(1,80) g(i);

INSERT INTO conversations(project_id,owner_login,role,title,updated_at)
    SELECT :'project','local','DEV','Example archived chat '||i,now()-i*interval '365 days'/500
    FROM generate_series(1,500) g(i);
INSERT INTO runs(conversation_id,kind,prompt,status,created_at,finished_at,progress,answer,dev,verify)
    SELECT c.id,'ask','Example question','complete',c.updated_at-i*interval '1 minute',
           c.updated_at-i*interval '1 minute','Done',repeat('Example answer. ',128),'',''
    FROM conversations c CROSS JOIN generate_series(1,65) g(i)
    WHERE c.project_id=:'project' AND c.title LIKE 'Example archived chat %';
COMMIT;
ANALYZE;
