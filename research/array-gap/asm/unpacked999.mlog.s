set w 0
INIT:
write 0 bank1 w
op add w w 1
jump INIT lessThan w 500
set p 3
OUTER:
op mul pp p p
jump SUM greaterThan pp 999
op sub j p 1
op shr j j 1
read x bank1 j
jump NEXT notEqual x 0
op mul t p 2
set m pp
INNER:
jump NEXT greaterThan m 999
op sub j m 1
op shr j j 1
write 1 bank1 j
op add m m t
jump INNER always
NEXT:
op add p p 2
jump OUTER always
SUM:
set sum 2
set count 1
set i 1
S:
jump PRINT greaterThanEq i 500
read x bank1 i
jump SK notEqual x 0
op mul t i 2
op add t t 1
op add sum sum t
op add count count 1
SK:
op add i i 1
jump S always
PRINT:
print "Primes up to "
print 999
print ": "
print count
print "\nSum: "
print sum
printflush message1
stop
