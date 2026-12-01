#!/bin/sh
cd "$(dirname "$0")/../.."
python3 -I -u scripts/qa/$1 > target/$1.out 2>&1
echo finished >> target/$1.out
