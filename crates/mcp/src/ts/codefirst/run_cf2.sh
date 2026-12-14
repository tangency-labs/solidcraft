#!/bin/bash
# run_cf2.sh ARM N. Round 2. MJ: code-first round-2 build on the mount with selector picks (brief_hard). EJ: round-2 build on
# the enclosure (brief_enc). DJ: round-2 build on the mount + drawing (brief_dwg). DG: main 0.64 on the same mount + drawing.
ARM=$1; N=$2; R=/home/bherbruck/storytold/ts-spike-agent; O=$R/codefirst/runs2/$ARM$N; mkdir -p $O
MAIN=/home/bherbruck/tlabs/ts-spike-main-bin/solidcraft-cli; CF=/home/bherbruck/tlabs/cf-bin3/solidcraft-cli; S=/home/bherbruck/tlabs/cf-start2
case $ARM in
  MJ) BIN=$CF; START=$S/mount2.scprt; FILE=mount.scprt; BRIEF=$R/exp/brief_hard.txt;;
  EJ|EK) BIN=$CF; START=$S/enclosure.scprt; FILE=enclosure.scprt; BRIEF=$R/codefirst/brief_enc.txt;;
  DJ) BIN=$CF; START=$S/dwg.scprt; FILE=mount.scprt; BRIEF=$R/codefirst/brief_dwg.txt;;
  DG) BIN=$MAIN; START=$S/dwg.scprt; FILE=mount.scprt; BRIEF=$R/codefirst/brief_dwg.txt;;
esac
W=/home/bherbruck/tlabs/ts-cf2-work/$ARM$N
cat > $O/mcp.json <<J
{"mcpServers":{"solidcraft":{"command":"ssh","args":["-o","BatchMode=yes","ms-a2","mkdir -p $W && cd $W && exec $BIN mcp --headless --allow-path $W"]}}}
J
ssh -o BatchMode=yes ms-a2 "rm -rf $W; mkdir -p $W && cp $START $W/$FILE"
mkdir -p /home/bherbruck/ts-agent-cwd/cf2-$ARM$N
cd /home/bherbruck/ts-agent-cwd/cf2-$ARM$N && env -u CLAUDE_CODE_CHILD_SESSION -u CLAUDE_CODE_SESSION_ID -u CLAUDE_CODE_MESSAGING_SOCKET -u CLAUDE_CODE_MESSAGING_TOKEN -u CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS \
  timeout 2400 claude -p --setting-sources "" --tools "" --strict-mcp-config --mcp-config $O/mcp.json --model opus --allowedTools "mcp__solidcraft" \
  --max-budget-usd 8 --output-format stream-json --verbose "$(sed "s#{W}#$W#g" $BRIEF)" < /dev/null > $O/stream.jsonl 2> $O/stderr.txt
echo "$ARM$N exit $?"
case $ARM in
  MJ) ssh -o BatchMode=yes ms-a2 "python3 ~/tlabs/ts-exp-grade-hard.py $MAIN $W /home/bherbruck/tlabs/oracle2.scprt; python3 ~/tlabs/cf-exp/cf_status.py $CF $W/mount_v2.scprt T '12 mm'" > $O/grade.json;;
  E?) ssh -o BatchMode=yes ms-a2 "python3 ~/tlabs/cf-grade-enc.py $MAIN $CF $W /home/bherbruck/tlabs/cf-start/enclosure_oracle.scprt; python3 ~/tlabs/cf-exp/cf_status.py $CF $W/enclosure_v2.scprt H '40 mm'" > $O/grade.json;;
  D*) ssh -o BatchMode=yes ms-a2 "python3 ~/tlabs/cf-exp/grade_dwg.py $MAIN $CF $W $S/dwg_oracle.scprt; python3 ~/tlabs/cf-exp/cf_status.py $CF $W/mount_v2.scprt T '12 mm'" > $O/grade.json;;
esac 2>> $O/stderr.txt
