#!/bin/bash
# All the scenarios of Axiom in Chromium (see run.sh). Prints PASS or FAIL for each one and the number of failures.
D=$(cd $(dirname $0) && pwd)
fails=0
for t in static_page:static click:click widget:widget form:form widgets:widgets widgets:widgetsmore widgets:cb widgets:all \
         cb2:cb2 cb3:cb3 links:links area:area calc:calc cell_entry:cell validate_page:validate at_page:at; do
  ex=${t%%:*}; name=${t##*:}
  if $D/run.sh $ex $name 2>&1 < /dev/null | grep -q "BROWSER ok"; then echo "PASS  $name"; else echo "FAIL  $name"; fails=$((fails+1)); fi
done
echo "$fails failures"
exit $fails
