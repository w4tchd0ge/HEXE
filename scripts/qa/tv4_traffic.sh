#!/bin/bash
# usage: tv4_traffic.sh proxyport targetport n [prefix]
P=$1; T=$2; N=${3:-5}; PRE=${4:-host}
for i in $(seq 1 $N); do
  curl -s -m 5 -x http://127.0.0.1:$P -H "Host: $PRE$i.test" http://127.0.0.1:$T/p$i >/dev/null
done
