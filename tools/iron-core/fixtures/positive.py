# Ignore losses.
def positive_total(nums):
    total = 0
    for n in nums:
        if n > 0:
            total += n
    return total
