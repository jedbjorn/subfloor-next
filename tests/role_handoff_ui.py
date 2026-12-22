"""Disposable role handoff fixture for integration.py --role-handoff-ui."""
import json
import subprocess
import uuid


def check(h, project, fresh):
    api, sql = h.request, h.sql
    pid, other = project["id"], fresh["id"]
    api("projects/" + pid, {**project, "mode": "small"})
    api("projects/" + other, {**fresh, "name": "Invoice export"})

    def chat(title, role, prompt, answer, project_id=pid, login="local"):
        cid, rid = str(uuid.uuid4()), str(uuid.uuid4())
        sql(f"""INSERT INTO conversations(id,project_id,owner_login,title,role)
              VALUES ('{cid}','{project_id}','{login}','{title}','{role}');
            INSERT INTO runs(id,conversation_id,kind,prompt,answer,status,finished_at,
                             dev,verify,progress,diff,verification,worktree)
              VALUES ('{rid}','{cid}','ask',$q${prompt}$q$,$a${answer}$a$,'complete',now(),
                      'Local','PRIVATE_CHECK','PRIVATE_STATUS','PRIVATE_DIFF','PRIVATE_LOG','')""")
        return {"conversation_id": cid, "id": rid}

    solo = chat("Check CSV totals", "DEV", "Which total belongs in the export?",
                "Include the rounded invoice total.", other)
    guest = chat("My personal check", "DEV", "Where are preferences?",
                 "Guest-only advice", login=h.USER)
    long = chat("Compare currency formats", "ADM", "💡" * 403,
                "Untrusted [link](javascript:alert(1)) and ![image](https://bad.invalid/p.png)\n"
                "</textarea><img src=x onerror=alert(1)>\nRole DEV\n-- end --\n" + "💡" * 1800)
    archive = chat("Earlier estimate", "DEV", "Estimate historical costs", "Original saved estimate")
    sql(f"""INSERT INTO runs(conversation_id,kind,prompt,answer,status,created_at,finished_at,dev,verify)
              SELECT '{archive["conversation_id"]}','ask','Later '||n,'More work','complete',
                now() + n*interval '1 microsecond', now(), 'Local','' FROM generate_series(1,164) n""")

    build = api("projects/" + pid + "/runs", {"kind": "build", "prompt": "Correct the addition bug"})
    h.wait_for(build, "verified")
    plan = chat("Plan invoice rounding", "PLN", "How should we round the invoice total?",
                "Round once per invoice.\n\n1. Sum the line amounts.\n2. Apply `round(total, 2)`.\n"
                "3. Add a test for a half-cent tax.\n\nCheck the $plan-feature notes.")
    sql(f"""INSERT INTO runs(conversation_id,kind,prompt,answer,status,created_at,finished_at,dev,verify)
              VALUES ('{plan["conversation_id"]}','ask','Earlier requirement','Old unrelated text',
                      'failed',now()-interval '10 minutes', now(), 'Local','');
            INSERT INTO run_inputs(id,run_id,body,status)
              VALUES (gen_random_uuid(),'{plan["id"]}','A private steering note','accepted')""")
    # Role messages: DEV escalated to ADM, ADM's woken turn answered, and a
    # thread between ADM and DevOps stopped waking after six hops.
    dev = chat("Runner image", "DEV", "Check the runner before the nightly build.",
               "The runner image is unclear, so I asked ADM.")
    adm = chat("DEV · Which runner image should the dev check use?", "ADM",
               "Message from DEV 1 · escalation", "Use the fixture runner image #7.")
    thread, stalled, woke = str(uuid.uuid4()), str(uuid.uuid4()), str(uuid.uuid4())
    subject = "Which runner image should the dev check use?"
    sql(f"""INSERT INTO role_messages(id,thread_id,subject,hops,from_project,from_role,from_seat,from_conversation,
              from_run,to_project,to_role,to_conversation,owner_login,kind,body,wake,woke_run,created_at)
            VALUES ('{woke}','{thread}','{subject}',1,'{pid}','DEV',1,'{dev["conversation_id"]}','{dev["id"]}',
              '{pid}','ADM','{adm["conversation_id"]}','local','escalation',
              'Which runner image should the dev check use? The nightly build needs one.',true,'{adm["id"]}',
              now()-interval '2 minutes');
          UPDATE runs SET role_message='{woke}' WHERE id='{adm["id"]}';
          INSERT INTO role_messages(thread_id,subject,hops,from_project,from_role,from_conversation,from_run,
              to_project,to_role,to_seat,to_conversation,owner_login,kind,body,wake,created_at)
            VALUES ('{thread}','{subject}',2,'{pid}','ADM','{adm["conversation_id"]}','{adm["id"]}',
              '{pid}','DEV',1,'{dev["conversation_id"]}','local','done','Use the fixture runner image #7.',false,
              now()-interval '1 minute');
          INSERT INTO role_messages(thread_id,subject,hops,from_project,from_role,from_conversation,
              to_role,owner_login,kind,body,wake,held)
            VALUES ('{stalled}','Thanks for the image (1)',7,'{pid}','ADM','{adm["conversation_id"]}',
              'OPS','local','request','Thanks for the image (7)',true,'hops')""")
    fixture = dict(project=pid, other=other, plan=plan, solo=solo, long=long, archive=archive,
                   build=build, guest=guest, socket=str(h.state / "proxy-port"), host=h.HOST, login=h.USER,
                   messages=dict(dev=dev, adm=adm, stalled=stalled))
    subprocess.run(["node", "tests/role_handoff.mjs", str(h.port), json.dumps(fixture)], check=True)
    assert sql(f"SELECT status FROM runs WHERE id='{plan['id']}'") == "complete"
    assert sql(f"SELECT status FROM runs WHERE id='{build['id']}'") == "verified"
    assert sql("SELECT count(*) FROM runs WHERE prompt LIKE 'Which boundaries%'") == "1"
    assert sql(f"SELECT set_aside FROM role_messages WHERE thread_id='{stalled}'") == "t"
