"""DEV sessions on joined work and sequential units in one disposable checkout."""
from pathlib import Path
import uuid
import time


def exercise(h, project):
    request, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    runs = url+"/runs"
    team = {**project, "mode":"small"}
    request(url,team)
    codex = {"provider":"codex","workload":"big","model":"standard"}
    claude = {"provider":"claude","workload":"medium","model":"sonnet","effort":"high"}
    body = {"kind":"sprint","selection":claude,"reviewer":codex,"planner":claude,"max_units":3}

    def launch(prompt, **extra):
        return request(runs,{**body,"prompt":prompt,**extra})

    def verify(prompt, status="verified", **extra):
        return wait(launch(prompt,**extra),status)

    def usage(row):
        return sql(f"""SELECT string_agg(step,',' ORDER BY recorded_at)
                      FROM model_usage WHERE run_id='{row['id']}'""")

    def ordered(row):
        return sorted(row["delivery"]["units"],key=lambda u:u["order"])

    def states(row):
        return [u["state"] for u in ordered(row)]

    def count(row,table):
        return int(sql(f"SELECT count(*) FROM {table} WHERE run_id='{row['id']}'"))

    def active(turn,unit):
        return h.await_input(turn,lambda row:row["delivery"].get("active_unit")==unit and row["input_open"])

    def sessions(row,step):
        return sql(f"""SELECT session_id FROM runs WHERE parent_run='{row['id']}' AND step='{step}'
                       ORDER BY created_at,id""").splitlines()

    # Each build has its own checkout. Only repairs see the joined candidate.
    joined=verify("UNITS_PAIR REV_TWO")
    repairs=sessions(joined,"repair")
    assert len(repairs)==2 and repairs[0]==repairs[1],repairs
    assert sql(f"SELECT count(*) FROM work_items WHERE run_id='{joined['id']}' AND unit_run IS NOT NULL")=="2"
    print("✓ The second repair of joined builds ran in the first repair's session",flush=True)

    h.earlier_flow()
    # PLN array order differs from execution. The only editing session
    # resumes with the previous edit still on disk, in the same checkout.
    key = str(uuid.uuid4())
    request(url+"/decisions",{"body":"Keep fractional amounts exact."})
    prompt = "UNITS_CHAIN PLN_ESTIMATE"
    row = verify(prompt,request_id=key,max_units=5)
    d = row["delivery"]
    assert usage(row)=="plan,unit2,unit3,unit1,review,conclusion"
    assert d["max_units"]==5 and not d.get("active_unit") and d["plan"]["estimate_minutes"]==[2,5]
    assert [u["id"] for u in d["units"]]==[1,2,3] and states(row)==["done"]*3
    report, fix, tests = ordered(row)
    assert [u["id"] for u in ordered(row)]==[2,3,1]
    assert [u["requires"] for u in ordered(row)]==[[],[2],[3]]
    assert report["kind"]=="report" and "subtracts" in report["summary"]
    assert report["before"]==d["plan"]["tree"]==report["after"]==fix["before"]
    assert fix["before"]!=fix["after"]==tests["before"]!=tests["after"]==d["rounds"][0]["tree"]
    assert [u["resumed"] for u in ordered(row)]==[False,False,True]
    assert all(u["started_ms"]<=u["ended_ms"] and u["summary"] in row["answer"] for u in ordered(row))
    assert report["ended_ms"]<=fix["started_ms"] and fix["ended_ms"]<=tests["started_ms"]
    assert all(u["developer"]["provider"]=="claude" for u in ordered(row))
    assert [u["step"] for u in request("models")["recent"][:6]]==usage(row).split(",")[::-1]
    assert "test_total.py" in row["diff"] and "calculator.py" in row["diff"]
    assert "a - b" in Path(project["path"],"calculator.py").read_text()
    assert count(row,"delivery_patches")==0 and count(row,"delivery_documents")==1
    board=next(r for r in request("state?project="+pid)["sprints"] if r["id"]==row["id"])
    assert all(set(u).isdisjoint({"task","summary","before","after"}) for u in ordered(board))
    request("state?review="+row["id"],remote=h.USER,status=404)
    assert launch(prompt,request_id=key,max_units=5)["id"]==row["id"]
    request(runs,{**body,"prompt":prompt,"request_id":key},status=409)
    print("✓ 2→3→1 dependency order, isolated investigation, compatible session reuse, combined receipt and private retry",flush=True)

    middle=verify("UNITS_BETWEEN")
    resumed=[u["resumed"] for u in ordered(middle)]
    assert resumed==[False,False,True],resumed
    print("✓ A report between builds reaches the original editing session",flush=True)

    turn=launch("UNITS_STEER REV_REPAIR")
    for unit in (1,2):
        active(turn,unit)
        request(f"runs/{turn['id']}/route",{"role":"DEV","provider":"claude","model":"sonnet",
                                            "effort":"low" if unit==1 else "high"})
        h.cli("steer",turn["id"],"Keep cents and finish now","--unit",str(unit))
    changed=wait(turn,"verified")
    assert [u["developer"]["effort"] for u in ordered(changed)]==["high","low"]
    assert [u["resumed"] for u in ordered(changed)]==[False,True]
    assert changed["delivery"]["rounds"][-1]["developer"]["effort"]=="high"
    assert sessions(changed,"unit")==sessions(changed,"repair")*2
    print("✓ Changing effort on the same model kept the build and repair session",flush=True)

    # Real checked Git patches and two loopback exercises. One fix and one
    # release of project-facing records for the cumulative change.
    import drive
    def configure(script="",check=h.CHECK):
        target=next(e for e in request(url+"/environments")["environments"] if e["id"]==project["machine_id"])
        request(url+"/environments",{"action":"configure","id":target["id"],"revision":target["settings_revision"],
            "verify":check,"live_drive":script,"activate":True,"packs":[]})
    configure(drive.HTTP,h.CHECK+"\npython3 -B test_total.py")
    turn=launch("UNITS_CHAIN UNITS_STEER REV_REPAIR REV_LOW",selection=codex,reviewer=claude,live_drive=True)
    steer="runs/"+turn["id"]+"/steer"
    a=active(turn,3)
    assert request("runs/"+turn["id"]+"/activity")["active_unit"]==3
    assert states(a)==["done","active","pending"]
    first={**h.update("Preserve cents and finish now"),"unit":3,"stage":"development","round":1}
    request(steer,h.update("Draft with no recipient"),status=409)
    assert request(steer,first)["unit"]==3
    b=active(turn,1)
    assert states(b)==["done","done","active"] and "calculator.py" in b["diff"]
    assert request(steer,first)=={"id":first["id"],"status":"accepted","unit":3}
    request(steer,{**first,"id":str(uuid.uuid4())},status=409)
    request(steer,{**first,"id":str(uuid.uuid4()),"unit":1,"stage":"repair"},status=409)
    assert h.cli("steer",turn["id"],"Use fractional values and finish now","--unit","1")["unit"]==1
    full=wait(turn,"verified")
    assert [i["unit"] for i in full["inputs"]]==[3,1]
    assert all(i["status"]=="accepted" and i["provider"]=="codex" for i in full["inputs"])
    assert request(steer,first)["status"]=="accepted"
    assert usage(full)=="plan,unit2,unit3,unit1,review,repair,recheck,conclusion"
    assert count(full,"delivery_patches")==count(full,"delivery_flags")==count(full,"delivery_documents")==1
    initial,repair=full["delivery"]["rounds"]
    assert initial["tree"]==ordered(full)[-1]["after"]!=repair["tree"]
    for i,r in enumerate((initial,repair),1):
        assert r["check"]=="passed" and r["drive"]["passed"] and "Live result: 5" in r["drive"]["log"]
        assert ("Original" if i==1 else "Repaired") in r["drive"]["log"]
        patch=request(f"runs/{full['id']}/patch?round={i}",raw=True)[1]
        assert b"test_total.py" in patch and (b"test_add.py" in patch)==(i==2)
    configure()
    print("✓ Unit-bound steering with retries, cumulative patches and Live drive, one grouped fix, flag and conclusion",flush=True)

    # sc plan ready refuses a plan that cannot run and says why, in the same turn.
    for marker,why in (("UNITS_INVALID","circle"),("UNITS_MISSING","not there"),("UNITS_REPORT_ONLY","build something"),
                       ("UNITS_CHAIN","at most 2 units")):
        invalid=verify(marker,"blocked",max_units=2)
        assert why in invalid["delivery"]["plan"]["reason"]
        assert usage(invalid)=="plan" and not invalid["diff"] and not invalid["delivery"]["rounds"]
    infeasible=verify("PLN_IMPOSSIBLE UNITS_INVALID","blocked")
    assert usage(infeasible)=="plan" and "unavailable" in infeasible["delivery"]["plan"]["reason"]
    for changes in ({"max_units":0},{"max_units":11},{"planner":None},{"kind":"build","planner":None}):
        request(runs,{**body,"prompt":"Invalid permission",**changes},status=400)
    wide=verify("UNITS_TEN",max_units=10)
    assert wide["delivery"]["max_units"]==10 and len(wide["delivery"]["units"])==10
    steps=usage(wide).split(",")
    assert steps[0]=="plan" and steps[-2:]==["review","conclusion"] and sorted(steps[1:-2])==sorted(f"unit{n}" for n in range(1,11))
    assert all(f"test_extra_{n}.py" in wide["diff"] for n in range(3,11))
    for marker in ("UNITS_ONE","UNITS_ZERO","Single development"):
        single=verify(marker)
        assert usage(single)=="plan,lead,review,conclusion" and not single["delivery"].get("units")
    ordinary=wait(h.cli("run",pid,"sprint","UNITS_INDEPENDENT","--plan","--max-units","3",
                        "--plan-provider","codex","--review-provider","codex","--provider","claude"),"verified")
    assert usage(ordinary)=="plan,unit1,unit2,review,conclusion" and ordered(ordinary)[1]["requires"]==[]
    print("✓ Launch ceiling of ten units, malformed graphs, infeasibility, ordinary single DEV choice and independent units",flush=True)

    # Live usage reported by DEV after its first unit governs the next
    # authorized unit, including an investigation preceding all edits.
    def preset(allow):
        request(url+"/presets",{"role":"DEV",**codex,
            "fallback":{"provider":"claude","model":"sonnet","allow_unknown":allow}})
    def reset():
        sql("UPDATE rate_windows SET reset_at=1 WHERE login='local'")
    auto={"workload":"big"}
    preset(True)
    for chain in ("UNITS_PAIR","UNITS_CHAIN"):
        prior=request(runs,{"kind":"ask","prompt":"Remember TOTALS_CHECK_CONTEXT","selection":codex})
        wait(prior,"complete")
        routed=verify(chain+" UNITS_ROUTE UNITS_CONTEXT",selection=auto,reviewer=claude,conversation_id=prior["conversation_id"])
        units=ordered(routed)
        assert routed["provider"]==units[0]["developer"]["provider"]=="codex"
        assert all(u["developer"]["provider"]=="claude" and "90%" in u["route_reason"] for u in units[1:])
        assert not units[1]["resumed"] and (len(units)==2 or units[2]["resumed"])
        assert routed["delivery"]["rounds"][0]["developer"]["provider"]=="claude"
        assert sql(f"SELECT session_id IS NULL FROM runs WHERE id='{routed['id']}'")=="t"
        reset()
    prior=verify("UNITS_PAIR TOTALS_CHECK_CONTEXT",selection=auto,reviewer=claude)
    routed=verify("UNITS_PAIR UNITS_ROUTE UNITS_CONTEXT",selection=auto,reviewer=claude,conversation_id=prior["conversation_id"])
    assert [u["resumed"] for u in ordered(routed)]==[True,False]
    reset()
    preset(False)
    blocked=verify("UNITS_PAIR UNITS_ROUTE","blocked",selection=auto,reviewer=claude)
    assert states(blocked)==["done","pending"] and usage(blocked)=="plan,unit1" and "unknown" in blocked["progress"]
    assert "calculator.py" in blocked["diff"] and not blocked["delivery"]["rounds"]
    manual=verify("UNITS_PAIR UNITS_ROUTE",selection=codex,reviewer=claude)
    assert [u["developer"]["provider"] for u in ordered(manual)]==["codex"]*2
    reset()
    request(url+"/presets",{"role":"DEV","provider":"codex","workload":"big"})
    print("✓ Live reserve after edit and investigation, clean DEV context on fallback, manual override and unknown quota stop",flush=True)

    # A decision is terminal and still present in chat after a new answer.
    for marker,steps in (("UNITS_QUESTION UNITS_LONG","plan,unit1"),
                         ("UNITS_CHAIN UNITS_REPORT_QUESTION","plan,unit2")):
        stopped=verify(marker,"blocked",selection=codex)
        assert usage(stopped)==steps and not stopped["delivery"]["rounds"] and not count(stopped,"delivery_documents")
        assert states(stopped)==["stopped"]+["pending"]*(len(ordered(stopped))-1)
        question=stopped["question"]
        assert question not in stopped["answer"]
        # A long report is kept whole.
        assert (ordered(stopped)[0]["summary"].count("水")==9000)==("UNITS_LONG" in marker)
        assert bool(stopped["diff"])==("UNITS_LONG" in marker)
        current=next(q for q in request("check-in")["questions"] if q["id"]==stopped["id"])
        assert current["question"]==question
        answer=wait(request(runs,{"kind":"ask","conversation_id":stopped["conversation_id"],
                                   "prompt":"repeat context","selection":claude}),"complete")
        assert question in answer["answer"] and not answer["context_stats"]["resumed"]
        assert all(q["id"]!=stopped["id"] for q in request("check-in")["questions"])
    request(url,{**team,"verify":"grep 'a - b' calculator.py"})
    empty=verify("Keep subtraction UNITS_CHAIN UNITS_EMPTY REV_UNCHANGED")
    assert usage(empty)=="plan,unit2,unit3,unit1,review,conclusion" and not empty["diff"]
    assert states(empty)==["done"]*3 and empty["delivery"]["rounds"][0]["verdict"]=="approved"
    assert not count(empty,"pull_requests") and count(empty,"delivery_documents")==1
    request(url,team)
    trailing=verify("UNITS_TRAILING")
    assert ordered(trailing)[-1]["kind"]=="report" and ordered(trailing)[-1]["before"]==ordered(trailing)[-1]["after"]
    assert sql(f"SELECT session_id IS NULL FROM runs WHERE id='{trailing['id']}'")=="t"
    print("✓ Long questions survive follow-up history, investigation stop, empty candidate approved and trailing report isolated",flush=True)

    # The inspection copy is disposable and read-only to the step. Should
    # anything change it, the host drops the report.
    # A separate edit to the real checkout stops the next assignment while
    # retaining the completed investigation against the previous snapshot.
    scratch=h.state/"runner-scratch"
    corrupt=launch("UNITS_CHAIN UNITS_DELAY_REPORT")
    h.await_input(corrupt,lambda row:row["delivery"].get("active_unit")==2 and any(scratch.rglob("candidate/calculator.py")))
    for copy in scratch.rglob("candidate/calculator.py"):
        copy.write_text(copy.read_text()+"# untrusted\n")
    corrupt=wait(corrupt,"blocked")
    assert states(corrupt)==["stopped","pending","pending"] and "Review copy changed" in corrupt["progress"],corrupt
    assert "a - b" in Path(corrupt["worktree"],"calculator.py").read_text()
    turn=launch("UNITS_CHAIN UNITS_DELAY_REPORT")
    held=h.await_input(turn,lambda row:row["delivery"].get("active_unit")==2 and any(scratch.rglob("changes.patch")))
    assert not held["input_open"]
    request("runs/"+turn["id"]+"/steer",{**h.update("Do this instead"),"unit":2},status=409)
    private=Path(held["worktree"])
    assert private.parent==h.state/"worktrees"
    (private/"unrelated.txt").write_text("Concurrent edit")
    changed=wait(turn,"blocked")
    assert states(changed)==["stopped","pending","pending"] and "Candidate changed" in changed["progress"]
    assert usage(changed)=="plan,unit2" and not count(changed,"delivery_documents")
    assert (private/"unrelated.txt").read_text()=="Concurrent edit"
    print("✓ Confined report rejects steering and mutation, concurrent worktree edit stops dispatch",flush=True)

    for action in ("cancel","settings","restart"):
        # Stop in unit two of three, leaving the regression test report pending.
        turn=launch("UNITS_TRAILING UNITS_STEER",selection=codex,reviewer=claude,request_id=str(uuid.uuid4()))
        active(turn,1)
        path="runs/"+turn["id"]
        correction={**h.update("Keep cents and finish now"),"unit":1}
        request(path+"/steer",correction)
        saved=active(turn,2)
        assert usage(turn)=="plan,unit1" and "calculator.py" in saved["diff"]
        if action=="cancel":
            request(path+"/cancel",{})
        elif action=="settings":
            configure(check="exit 9")
        else:
            h.daemon.kill()
            h.daemon.wait(timeout=10)
            h.launch()
            # Unit two is a step of its own: it runs again in the same
            # worktree with unit one's edit, and unit one is not run again.
            again=active(turn,2)
            assert again["worktree"]==saved["worktree"] and again["diff"]==saved["diff"]
            assert usage(again)=="plan,unit1"
            assert sql(f"SELECT restarts FROM runs WHERE parent_run='{turn['id']}' AND step='unit' AND status='running'")=="1"
            request(path+"/steer",{**h.update("Keep cents and finish now"),"unit":2})
            row=wait(turn,"verified")
            assert states(row)==["done"]*3 and usage(row)=="plan,unit1,unit2,unit3,review,conclusion"
            assert Path(row["worktree"],"test_total.py").exists() and not list(scratch.iterdir())
            continue
        row=wait(turn,"cancelled" if action=="cancel" else "blocked")
        assert states(row)==["done","stopped","pending"] and not row["delivery"].get("active_unit")
        assert usage(row)=="plan,unit1" and not row["delivery"]["rounds"] and not count(row,"delivery_documents")
        assert row["diff"]==saved["diff"] and row["answer"]==saved["answer"] and not row["input_open"]
        assert request(path+"/steer",correction)["status"]=="accepted"
        assert not Path(row["worktree"],"test_total.py").exists()
        assert ordered(row)[1]["ended_ms"]
        if action=="settings":
            configure()
    print("✓ Cancel and changed dev settings keep the prior patch, steering and usage; after a hard restart unit two resumed in its worktree and the sprint finished",flush=True)

    # The owner's session cannot inspect the invited operator's private unit
    # history. Losing the grant closes the active edit and keeps the rest idle.
    profile=Path(request("connections/profile",{"login":h.USER})["home"])
    assert profile.parent==h.state/"profiles"
    (profile/"connected").touch()
    guest=request(runs,{**body,"prompt":"UNITS_TRAILING UNITS_SECOND_HOLD","selection":codex},remote=h.USER)
    review="state?review="+guest["id"]
    request(review,status=404)
    for _ in range(150):
        private=request(review,remote=h.USER)["runs"][-1]
        if private["input_open"] and private["delivery"].get("active_unit")==2:
            break
        time.sleep(.05)
    else:
        raise AssertionError(private)
    request(url+"/members",{"login":h.USER,"role":"remove"})
    for _ in range(120):
        if sql(f"SELECT status FROM runs WHERE id='{guest['id']}'")=="cancelled":
            break
        time.sleep(.05)
    else:
        raise AssertionError(guest)
    request(review,remote=h.USER,status=403)
    assert usage(guest)=="plan,unit1" and not count(guest,"delivery_documents")
    assert sql(f"SELECT delivery#>>'{{units,1,state}}' FROM runs WHERE id='{guest['id']}'")=="stopped"
    print("✓ Access revocation while editing a private candidate closes the unit and stops the sprint",flush=True)

    # Only the repair resumes. A missing session gets one attempt, then a
    # fresh repair with the finding, not a second try at the lost session.
    for lead,config in ((claude,"CLAUDE_CONFIG_DIR"),(codex,"CODEX_HOME")):
        home=Path(h.env[config])
        fault=home/"resume-fault"
        fault.write_text("gone")
        done=verify("REV_REPAIR",kind="build",selection=lead,planner=None,max_units=1)
        fault.unlink()
        original,=sessions(done,"develop")
        fresh,=sessions(done,"repair")
        assert (home/"resume-attempts").read_text().splitlines()==[original]
        assert fresh and fresh!=original
    print("✓ Claude Code and Codex each tried a lost DEV session once and verified the fresh repair",flush=True)

    # Hold REV between the build and its repair. The disposable ACP child
    # counts resume requests in that session, including a rejected request.
    import opencode
    import ops_admin
    from pr_watch import until
    h.crash()
    opencode.configure(h)
    fake=Path(h.env["SF_OPENCODE"])
    ops_admin.private_copy(fake,fake,"    assert memo.read_text() == session",r'''
    with (DATA / "attempts").open("a") as log:
        log.write("resume\n")
    if (DATA / "reject-once").exists():
        (DATA / "reject-once").unlink()
        reject(start)
''')
    h.launch()
    holds=Path(h.env["CODEX_HOME"])/"holds"
    for mode in ("reject-once","reject-resume","gone"):
        turn=launch(f"REV_REPAIR HOLD:{mode}",kind="build",selection=opencode.DEV,planner=None,max_units=1)
        until((holds/(mode+".started")).exists,what="review before repair")
        original,=sessions(turn,"develop")
        data=h.state/"profiles/local/opencode"/original/"data"
        if mode=="gone":
            data.rename(data.with_name("lost"))
        else:
            (data/mode).touch()
        (holds/mode).touch()
        done=wait(turn,"blocked" if mode=="reject-resume" else "verified")
        if mode=="gone":
            fresh,=sessions(done,"repair")
            assert fresh!=original
            continue
        assert (data/"attempts").read_text().splitlines()==["resume","resume"]
        if mode=="reject-resume":
            assert "could not reopen" in done["progress"]
        else:
            assert sessions(done,"repair")==[original]
    print("✓ An early repair error retried the same session once; only a missing session started fresh",flush=True)
